import CodexKit
import Foundation
import Testing

@testable import SimbiAudio
@testable import SimbiKit

/// A transcriber that fails on cue: each cue answers with its scripted
/// failures first, then with its text.
private actor ScriptedTranscriber: Transcriber {
    typealias Failure = TranscriptionClient.TranscriptionError

    private var failures: [Int: [Failure]]
    /// Cues that fail this way every time.
    private var always: [Int: Failure]
    private let text: @Sendable (Int) -> String
    private(set) var attempts: [Int: Int] = [:]

    init(
        failures: [Int: [Failure]] = [:], always: [Int: Failure] = [:],
        text: @escaping @Sendable (Int) -> String = { "text \($0)" }
    ) {
        self.failures = failures
        self.always = always
        self.text = text
    }

    func recover() { always = [:] }

    func transcribe(webmFile: URL) async throws -> String {
        let cue = Int(webmFile.deletingPathExtension().lastPathComponent)!
        attempts[cue, default: 0] += 1
        _ = try Data(contentsOf: webmFile)
        if let failure = always[cue] { throw failure }
        if failures[cue]?.isEmpty == false { throw failures[cue]!.removeFirst() }
        return text(cue)
    }
}

/// What happens to a recording's segments between the microphone and
/// transcript.vtt when uploads fail, the app quits or the note moves.
@Suite("Transcription queue")
struct TranscriptionQueueTests {
    private static let quick = TranscriptionRetryPolicy(
        backoff: [.milliseconds(1), .milliseconds(1)], holdDelay: .milliseconds(20),
        maxServerErrorHolds: 3)

    private func makeNote() throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-queue-\(UUID().uuidString)/Note", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    private func remove(_ note: URL) {
        try? FileManager.default.removeItem(at: note.deletingLastPathComponent())
    }

    private func pipeline(
        _ note: URL, _ transcriber: any Transcriber, policy: TranscriptionRetryPolicy = quick
    ) -> RecordingPipeline {
        // Speech with a long pause in the middle: two cues per session.
        RecordingPipeline(
            noteFolderURL: note, transcriber: transcriber,
            diarizer: FakeDiarizer { (38...117).contains($0) ? .silence : .speech(slot: 0) },
            vad: FakeVad { !(12...36).contains($0) }, retryPolicy: policy)
    }

    /// Records one session of two cues.
    private func record(_ pipeline: RecordingPipeline) async throws {
        try await pipeline.start()
        let tone = (0..<(150 * 1280)).map { 0.4 * sin(2 * .pi * 300 * Float($0) / 16000) }
        try await pipeline.ingest(samples: tone)
        try await pipeline.stop()
    }

    private func cues(_ note: URL) throws -> [Int: String] {
        let text = try String(contentsOf: VTT.fileURL(noteFolder: note), encoding: .utf8)
        var cues: [Int: String] = [:]
        for case .cue(let index, _, _, _, let text, _) in try VTTParser.parse(text).entries {
            cues[index] = text
        }
        return cues
    }

    private func files(_ directory: URL) -> Set<String> {
        Set((try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? [])
    }

    private func waitForHold(
        _ hold: TranscriptionHold, _ pipeline: RecordingPipeline
    ) async {
        for await status in await pipeline.transcriptionUpdates() where status.hold == hold {
            return
        }
    }

    @Test(
        "being offline, signed out or rate limited only delays a cue",
        arguments: [
            ScriptedTranscriber.Failure.unreachable("offline"), .authUnavailable,
            .authRejected(status: 401), .rateLimited("429"),
        ])
    fileprivate func outagesOnlyDelay(failure: ScriptedTranscriber.Failure) async throws {
        let note = try makeNote()
        defer { remove(note) }
        // Far more often than any retry limit.
        let transcriber = ScriptedTranscriber(failures: [1: Array(repeating: failure, count: 12)])
        let pipeline = pipeline(note, transcriber)
        try await record(pipeline)
        await pipeline.waitUntilTranscribed()
        #expect(try cues(note) == [1: "text 1", 2: "text 2"])
        #expect(files(NoteLayout.pendingDirURL(noteFolder: note)).isEmpty)
        #expect(files(NoteLayout.failedDirURL(noteFolder: note)).isEmpty)
    }

    @Test("the hold says why, and clears once uploads work again")
    func holdIsReported() async throws {
        let note = try makeNote()
        defer { remove(note) }
        let transcriber = ScriptedTranscriber(
            always: [1: .unreachable("offline"), 2: .unreachable("offline")])
        let pipeline = pipeline(note, transcriber)
        try await record(pipeline)
        await waitForHold(.offline, pipeline)
        await transcriber.recover()
        await pipeline.waitUntilTranscribed()
        var status = await pipeline.transcriptionUpdates().makeAsyncIterator()
        #expect(await status.next() == TranscriptionStatus(hold: nil, isComplete: true))
    }

    @Test("a segment the server chokes on is given up on, without blocking the others")
    func serverErrorsAreBounded() async throws {
        let note = try makeNote()
        defer { remove(note) }
        let transcriber = ScriptedTranscriber(always: [1: .serverError("500")])
        let pipeline = pipeline(note, transcriber)
        try await record(pipeline)
        await pipeline.waitUntilTranscribed()
        #expect(try cues(note) == [1: "[inaudible]", 2: "text 2"])
        #expect(files(NoteLayout.failedDirURL(noteFolder: note)) == ["1.webm", "1.json"])
    }

    @Test("the hold ends when the last cue is given up on")
    func givingUpEndsHold() async throws {
        let note = try makeNote()
        defer { remove(note) }
        let transcriber = ScriptedTranscriber(always: [1: .serverError("500"), 2: .serverError("500")])
        let pipeline = pipeline(note, transcriber)
        try await record(pipeline)
        await waitForHold(.serverBusy, pipeline)
        await pipeline.waitUntilTranscribed()
        #expect(try cues(note) == [1: "[inaudible]", 2: "[inaudible]"])
        var status = await pipeline.transcriptionUpdates().makeAsyncIterator()
        #expect(await status.next() == TranscriptionStatus(hold: nil, isComplete: true))
    }

    @Test(
        "a cue given up on is still tried again when the app died while keeping its audio",
        arguments: [["1.webm", "1.json"], ["1.json"]])
    func interruptedGiveUpIsRetried(notYetMoved: [String]) async throws {
        let note = try makeNote()
        defer { remove(note) }
        let failing = pipeline(note, ScriptedTranscriber(always: [1: .requestFailed("400")]))
        try await record(failing)
        await failing.waitUntilTranscribed()
        for name in notYetMoved {
            try FileManager.default.moveItem(
                at: NoteLayout.failedDirURL(noteFolder: note).appending(path: name),
                to: NoteLayout.pendingDirURL(noteFolder: note).appending(path: name))
        }

        try await pipeline(note, ScriptedTranscriber()).resumePendingTranscription()
        #expect(try cues(note) == [1: "text 1", 2: "text 2"])
        #expect(files(NoteLayout.pendingDirURL(noteFolder: note)).isEmpty)
        #expect(files(NoteLayout.failedDirURL(noteFolder: note)).isEmpty)
    }

    @Test("a cue that was given up on is tried again when the note is next opened")
    func failedCueIsRetried() async throws {
        let note = try makeNote()
        defer { remove(note) }
        try await {
            let failing = pipeline(note, ScriptedTranscriber(always: [1: .requestFailed("400")]))
            try await record(failing)
            await failing.waitUntilTranscribed()
        }()
        #expect(try cues(note)[1] == "[inaudible]")

        try await pipeline(note, ScriptedTranscriber()).resumePendingTranscription()
        #expect(try cues(note) == [1: "text 1", 2: "text 2"])
        #expect(files(NoteLayout.failedDirURL(noteFolder: note)).isEmpty)
    }

    @Test("a cue the user filled in by hand is not overwritten by a retry")
    func handWrittenCueIsKept() async throws {
        let note = try makeNote()
        defer { remove(note) }
        let failing = pipeline(note, ScriptedTranscriber(always: [1: .requestFailed("400")]))
        try await record(failing)
        await failing.waitUntilTranscribed()
        let url = VTT.fileURL(noteFolder: note)
        try String(contentsOf: url, encoding: .utf8)
            .replacingOccurrences(of: "[inaudible]", with: "by hand")
            .write(to: url, atomically: true, encoding: .utf8)

        try await pipeline(note, ScriptedTranscriber()).resumePendingTranscription()
        #expect(try cues(note)[1] == "by hand")
    }

    @Test("a finished cue waiting behind an unfinished one survives a quit")
    func finishedCueSurvivesQuit() async throws {
        let note = try makeNote()
        defer { remove(note) }
        // Cue 2 has its text, but can't be written before cue 1.
        let slow = TranscriptionRetryPolicy(
            backoff: [.seconds(60)], holdDelay: .seconds(60), maxServerErrorHolds: 3)
        let transcriber = ScriptedTranscriber(always: [1: .requestFailed("400")])
        let quit = pipeline(note, transcriber, policy: slow)
        try await record(quit)
        while await transcriber.attempts[2] == nil { try await Task.sleep(for: .milliseconds(5)) }
        #expect(
            files(NoteLayout.pendingDirURL(noteFolder: note))
                == ["1.webm", "1.json", "2.webm", "2.json"])

        let relaunched = pipeline(note, ScriptedTranscriber())
        try await relaunched.resumePendingTranscription()
        await relaunched.waitUntilTranscribed()
        #expect(try cues(note) == [1: "text 1", 2: "text 2"])
    }

    @Test("text that would break the file format doesn't")
    func hostileText() async throws {
        let note = try makeNote()
        defer { remove(note) }
        let pipeline = pipeline(
            note, ScriptedTranscriber(text: { _ in "one\n\n2\n00:00:01.000 --> 00:00:02.000\ntwo" }))
        try await record(pipeline)
        await pipeline.waitUntilTranscribed()
        #expect(try cues(note).keys.sorted() == [1, 2])
    }

    @Test("a transcript that can't be written waits and is written later")
    func unwritableTranscript() async throws {
        let note = try makeNote()
        defer { remove(note) }
        // A folder in the file's place refuses every write.
        let blocker = VTT.fileURL(noteFolder: note)
        try FileManager.default.createDirectory(at: blocker, withIntermediateDirectories: true)
        let pipeline = pipeline(note, ScriptedTranscriber())
        try await record(pipeline)
        await waitForHold(.cannotSave, pipeline)
        #expect(files(NoteLayout.pendingDirURL(noteFolder: note)).count == 4)

        try FileManager.default.removeItem(at: blocker)
        await pipeline.waitUntilTranscribed()
        #expect(try cues(note) == [1: "text 1", 2: "text 2"])
    }

    @Test("a renamed note keeps transcribing at its new path and never reappears at the old one")
    func movedNote() async throws {
        let note = try makeNote()
        defer { remove(note) }
        let offline = pipeline(
            note,
            ScriptedTranscriber(always: [1: .unreachable("offline"), 2: .unreachable("offline")]))
        try await record(offline)
        await waitForHold(.offline, offline)

        let moved = note.deletingLastPathComponent().appending(path: "Renamed")
        await offline.retire()
        await offline.waitUntilTranscribed()  // nobody is left hanging
        try FileManager.default.moveItem(at: note, to: moved)
        let reopened = pipeline(moved, ScriptedTranscriber())
        try await reopened.resumePendingTranscription()
        await reopened.waitUntilTranscribed()

        #expect(try cues(moved) == [1: "text 1", 2: "text 2"])
        try await Task.sleep(for: .milliseconds(60))  // several hold delays
        #expect(!FileManager.default.fileExists(atPath: note.path))
    }

    @Test("a speaker renamed while recording keeps the name")
    func renameDuringRecording() async throws {
        let note = try makeNote()
        defer { remove(note) }
        let pipeline = pipeline(note, ScriptedTranscriber())
        try await record(pipeline)
        await pipeline.waitUntilTranscribed()
        try await pipeline.renameSpeaker(from: "Speaker 1", to: "Dana")
        try await record(pipeline)
        await pipeline.waitUntilTranscribed()
        let text = try String(contentsOf: VTT.fileURL(noteFolder: note), encoding: .utf8)
        #expect(text.contains("<v Dana>text 1"))
        #expect(text.contains("<v Speaker 1>text 3"))
    }
}
