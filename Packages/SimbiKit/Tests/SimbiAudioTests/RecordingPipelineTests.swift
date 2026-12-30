import CodexKit
import Foundation
import Testing

@testable import SimbiAudio
@testable import SimbiKit

/// Scripted diarizer: labels each session-local frame via `script`, emits
/// finalized frames in bursts of `DiarizerPreset.chunkFrames` like the real
/// Nemotron stream (§1 fact 2), with no lag (lag only delays decisions; the
/// engine is per-frame). Counts the prepare/release lifecycle.
final class FakeDiarizer: DiarizerStream, @unchecked Sendable {
    let script: @Sendable (Int) -> FrameLabel
    private var bufferedSamples = 0
    private var emittedFrames = 0
    private(set) var prepared = false
    private(set) var releases = 0

    init(script: @escaping @Sendable (Int) -> FrameLabel) {
        self.script = script
    }

    func prepare() async throws {
        prepared = true
    }

    func resetSession() {
        bufferedSamples = 0
        emittedFrames = 0
    }

    func release() {
        prepared = false
        releases += 1
    }

    private func frames(_ range: Range<Int>) -> DiarizerFrames {
        var probabilities: [Float] = []
        for frame in range {
            var row = [Float](repeating: 0, count: DiarizerPreset.numSpeakers)
            if case .speech(let slot) = script(frame) {
                row[slot] = 1
            }
            probabilities.append(contentsOf: row)
        }
        return DiarizerFrames(
            startFrame: range.lowerBound, frameCount: range.count, probabilities: probabilities)
    }

    func push(_ samples: [Float]) throws -> DiarizerFrames? {
        precondition(prepared, "push before prepare")
        bufferedSamples += samples.count
        let burst = DiarizerPreset.chunkFrames
        let available = bufferedSamples / 1280
        guard available - emittedFrames >= burst else { return nil }
        let count = ((available - emittedFrames) / burst) * burst
        let range = emittedFrames..<(emittedFrames + count)
        emittedFrames += count
        return frames(range)
    }

    func finish() throws -> DiarizerFrames? {
        let available = bufferedSamples / 1280
        guard available > emittedFrames else { return nil }
        let range = emittedFrames..<available
        emittedFrames = available
        return frames(range)
    }
}

/// A diarizer that works like `FakeDiarizer` until it fails: from push
/// number `failAtPush` on (1-based), or at `finish()`.
final class FailingDiarizer: DiarizerStream, @unchecked Sendable {
    struct Failure: Error {}
    private let inner: FakeDiarizer
    private let failAtPush: Int?
    private let failAtFinish: Bool
    private var pushes = 0

    init(failAtPush: Int? = nil, failAtFinish: Bool = false, script: @escaping @Sendable (Int) -> FrameLabel) {
        inner = FakeDiarizer(script: script)
        self.failAtPush = failAtPush
        self.failAtFinish = failAtFinish
    }

    var releases: Int { inner.releases }
    func prepare() async throws { try await inner.prepare() }
    func resetSession() { inner.resetSession() }
    func release() { inner.release() }

    func push(_ samples: [Float]) throws -> DiarizerFrames? {
        pushes += 1
        if let failAtPush, pushes >= failAtPush { throw Failure() }
        return try inner.push(samples)
    }

    func finish() throws -> DiarizerFrames? {
        if failAtFinish { throw Failure() }
        return try inner.finish()
    }
}

/// Canned transcriber: every segment "transcribes" instantly to a fixed
/// string, no network. The pipeline requires an explicit transcriber, so
/// every test names this fake the way production names CodexTranscriber.
struct FakeTranscriber: Transcriber {
    var text: String = "[fake transcription]"

    func transcribe(webmFile: URL) async throws -> String { text }
}

/// Scripted VAD: verdict per completed 4096-sample chunk via `script`
/// (session-local chunk index), like the real Silero wrapper (§1/§3.1).
final class FakeVad: VadStream, @unchecked Sendable {
    let script: @Sendable (Int) -> Bool
    private var bufferedSamples = 0
    private var emittedChunks = 0

    init(script: @escaping @Sendable (Int) -> Bool) {
        self.script = script
    }

    func prepare() async throws {}

    func resetSession() {
        bufferedSamples = 0
        emittedChunks = 0
    }

    func addAudio(_ samples: [Float]) async throws -> [Bool] {
        bufferedSamples += samples.count
        var verdicts: [Bool] = []
        while (emittedChunks + 1) * 4096 <= bufferedSamples {
            verdicts.append(script(emittedChunks))
            emittedChunks += 1
        }
        return verdicts
    }
}

@Suite("RecordingPipeline", .serialized)
struct RecordingPipelineTests {
    private func makeNoteFolder() throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "pipeline-note-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    private func tone(frames: Int) -> [Float] {
        (0..<(frames * 1280)).map { i in
            0.4 * sin(2 * .pi * 300 * Float(i) / 16000)
        }
    }

    /// Polls until the outbox has drained into the transcript file.
    private func waitForTranscript(
        _ url: URL, entryCount: Int, timeout: TimeInterval = 5
    ) async throws -> VTTDocument {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if let text = try? String(contentsOf: url, encoding: .utf8),
                let document = try? VTTParser.parse(text),
                document.entries.count >= entryCount
            {
                return document
            }
            try await Task.sleep(for: .milliseconds(50))
        }
        let text = (try? String(contentsOf: url, encoding: .utf8)) ?? "<missing>"
        Issue.record("transcript did not reach \(entryCount) entries:\n\(text)")
        return try VTTParser.parse(text)
    }

    @Test("full session: silence-cut cues, tiling, session notes, then resume")
    func fullSessionAndResume() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        let vttURL = noteFolder.appending(path: "transcript.vtt")

        // Session shape: A speaks f0–37, silence f38–117 (6.4 s), A speaks
        // f118–149. Speech samples: [0, 48640) and [151040, 192000).
        let diarizer = FakeDiarizer { frame in
            switch frame {
            case 0..<38: return .speech(slot: 0)
            case 38..<118: return .silence
            default: return .speech(slot: 0)
            }
        }
        // Chunk verdict = majority overlap with the speech sample ranges:
        // chunks 0–11 speech (c11 is 87 % speech), 12–36 silent, 37+ speech.
        let vad = FakeVad { chunk in
            let lo = chunk * 4096
            let hi = lo + 4096
            let speech =
                max(0, min(hi, 48640) - lo)
                + max(0, min(hi, 192_000) - max(lo, 151_040))
            return speech * 2 >= 4096
        }
        let pipeline = RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: FakeTranscriber(),
            diarizer: diarizer, vad: vad)

        try await pipeline.start()
        // 150 frames = 12.00 s, ingested in 10-frame batches.
        let samples = tone(frames: 150)
        for batch in stride(from: 0, to: samples.count, by: 12800) {
            try await pipeline.ingest(samples: Array(samples[batch..<(batch + 12800)]))
        }
        try await pipeline.stop()

        // Uploads + discards tile the timeline (§5.1): the R1 cut lands at
        // f41 (three silent records after VAD flips at f38), R3 flushes at
        // 2 s of silence, R6 trims the rest of the pause to the 12-frame
        // pre-roll (last silent record f117 -> discard up to f106), and stop
        // uploads the remainder. The discarded span [3.28, 8.48) appears
        // only as a timestamp gap between the cues — no gap notes in v2.
        // session start + cue [0, 3.28) + cue [8.48, 12.0) + session end.
        let document = try await waitForTranscript(vttURL, entryCount: 4)
        guard document.entries.count == 4 else { return }

        guard case .sessionStart(1, _, 0) = document.entries[0] else {
            Issue.record("expected session 1 start, got \(document.entries[0])")
            return
        }
        guard case .cue(1, 0, let cue1End, "Speaker 1", _, false) = document.entries[1],
            abs(cue1End - 3.28) < 0.001
        else {
            Issue.record("expected cue 1 [0, 3.28], got \(document.entries[1])")
            return
        }
        guard case .cue(2, let cue2Start, 12.0, "Speaker 1", _, false) = document.entries[2],
            abs(cue2Start - 8.48) < 0.001
        else {
            Issue.record("expected cue 2 [8.48, 12.0], got \(document.entries[2])")
            return
        }
        guard case .sessionEnd(1, _, 12.0) = document.entries[3] else {
            Issue.record("expected session 1 end at 12.0, got \(document.entries[3])")
            return
        }

        // State and audio bookkeeping.
        let state = try NoteRecordingState.load(noteFolder: noteFolder)
        #expect(state.totalSamples == 192_000)
        #expect(state.sessionCount == 1)
        #expect(state.nextCueIndex == 3)
        #expect(state.activeSession == nil)

        let probe = try OpusWebMDecoder(fileURL: noteFolder.appending(path: "audio.webm"))
        #expect(probe.endMilliseconds == 12_000)

        // Pending files were consumed by the (stub) transcriber.
        let pending = try FileManager.default.contentsOfDirectory(
            at: noteFolder.appending(path: ".simbi/pending"), includingPropertiesForKeys: nil)
        #expect(pending.isEmpty)

        // --- Resume: session 2 appends, numbering continues. ---
        // (Session-local chunk indices restart; chunks 0–7 read speech.)
        try await pipeline.start()
        try await pipeline.ingest(samples: tone(frames: 25))  // 2 s of A
        try await pipeline.stop()

        // + session 2 start, cue 3, session 2 end
        let document2 = try await waitForTranscript(vttURL, entryCount: 7)
        guard document2.entries.count == 7 else { return }
        guard case .sessionStart(2, _, 12.0) = document2.entries[4] else {
            Issue.record("expected session 2 start at 12.0, got \(document2.entries[4])")
            return
        }
        guard case .cue(3, 12.0, 14.0, "Speaker 1", _, false) = document2.entries[5] else {
            Issue.record("expected cue 3 [12.0, 14.0], got \(document2.entries[5])")
            return
        }
        guard case .sessionEnd(2, _, 14.0) = document2.entries[6] else {
            Issue.record("expected session 2 end at 14.0, got \(document2.entries[6])")
            return
        }

        let state2 = try NoteRecordingState.load(noteFolder: noteFolder)
        #expect(state2.totalSamples == 224_000)
        #expect(state2.sessionCount == 2)

        // The appended audio.webm spans both sessions.
        let probe2 = try OpusWebMDecoder(fileURL: noteFolder.appending(path: "audio.webm"))
        #expect(probe2.endMilliseconds == 14_000)
    }

    @Test("crash recovery closes the unfinished session")
    func crashRecovery() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }

        let diarizer = FakeDiarizer { _ in .speech(slot: 0) }
        let pipeline = RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: FakeTranscriber(),
            diarizer: diarizer, vad: FakeVad { _ in true })
        try await pipeline.start()
        try await pipeline.ingest(samples: tone(frames: 30))
        // Simulate a crash: no stop(); state.json still has activeSession.
        let crashed = try NoteRecordingState.load(noteFolder: noteFolder)
        #expect(crashed.activeSession != nil)

        // A fresh pipeline (relaunch) starts a new session; recovery runs.
        let pipeline2 = RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: FakeTranscriber(),
            diarizer: FakeDiarizer { _ in .speech(slot: 0) },
            vad: FakeVad { _ in true })
        try await pipeline2.start()
        try await pipeline2.ingest(samples: tone(frames: 25))
        try await pipeline2.stop()

        let recovered = try NoteRecordingState.load(noteFolder: noteFolder)
        #expect(recovered.activeSession == nil)
        #expect(recovered.sessionCount == 2)
        // Session 1's audio survived (2.4 s), session 2 appended 2 s.
        #expect(recovered.totalSamples >= 30 * 1280)

        // s1 start, s1 end (recovery), s2 start, cue 1, s2 end.
        let document = try await waitForTranscript(
            noteFolder.appending(path: "transcript.vtt"), entryCount: 5)
        // Both sessions have start and end notes.
        let sessionEnds = document.entries.filter {
            if case .sessionEnd = $0 { return true }
            return false
        }
        #expect(sessionEnds.count == 2)
    }

    /// Never signed in: every upload pauses the queue, so cues stay on disk.
    private struct SignedOutTranscriber: Transcriber {
        func transcribe(webmFile: URL) async throws -> String {
            throw TranscriptionClient.TranscriptionError.authUnavailable
        }
    }

    private func relaunchedPipeline(_ noteFolder: URL) -> RecordingPipeline {
        RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: FakeTranscriber(),
            diarizer: FakeDiarizer { _ in .speech(slot: 0) }, vad: FakeVad { _ in true })
    }

    private func count(_ document: VTTDocument) -> (cues: Int, ends: Int) {
        document.entries.reduce(into: (cues: 0, ends: 0)) { result, entry in
            switch entry {
            case .cue: result.cues += 1
            case .sessionEnd: result.ends += 1
            default: break
            }
        }
    }

    @Test("cues left by a signed-out recording finish after a relaunch, without recording again")
    func resumesPendingTranscription() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        let signedOut = RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: SignedOutTranscriber(),
            diarizer: FakeDiarizer { _ in .speech(slot: 0) }, vad: FakeVad { _ in true })
        try await signedOut.start()
        try await signedOut.ingest(samples: tone(frames: 30))
        try await signedOut.stop()
        let before = try NoteRecordingState.load(noteFolder: noteFolder)

        let relaunched = relaunchedPipeline(noteFolder)
        try await relaunched.resumePendingTranscription()
        // Opening the note again must not queue the same cues twice.
        try await relaunched.resumePendingTranscription()

        let vttURL = noteFolder.appending(path: "transcript.vtt")
        let document = try await waitForTranscript(vttURL, entryCount: 3)
        #expect(count(document) == (cues: 1, ends: 1))
        #expect(try NoteRecordingState.load(noteFolder: noteFolder) == before)

        // The next recording continues as session 2 and closes session 1 only once.
        try await relaunched.start()
        try await relaunched.ingest(samples: tone(frames: 30))
        try await relaunched.stop()
        let final = try await waitForTranscript(vttURL, entryCount: 6)
        #expect(count(final) == (cues: 2, ends: 2))
    }

    @Test("resuming closes a crashed session without recording again")
    func resumeRecoversCrash() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        let crashed = relaunchedPipeline(noteFolder)
        try await crashed.start()
        try await crashed.ingest(samples: tone(frames: 30))

        try await relaunchedPipeline(noteFolder).resumePendingTranscription()

        let state = try NoteRecordingState.load(noteFolder: noteFolder)
        #expect(state.activeSession == nil)
        #expect(state.sessionCount == 1)
        #expect(state.totalSamples >= 30 * 1280)
        let document = try await waitForTranscript(
            noteFolder.appending(path: "transcript.vtt"), entryCount: 2)
        #expect(count(document) == (cues: 0, ends: 1))
    }

    @Test("resuming leaves a live recording and an unfinished import alone")
    func resumeLeavesActiveWorkAlone() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        let live = relaunchedPipeline(noteFolder)
        try await live.start()
        try await live.ingest(samples: tone(frames: 30))
        try await live.resumePendingTranscription()
        #expect(try NoteRecordingState.load(noteFolder: noteFolder).activeSession != nil)
        try await live.stop()

        let importFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: importFolder) }
        try NoteRecordingState(
            nextCueIndex: 2, sessionCount: 1, totalSamples: 16_000,
            activeImport: .init(fileName: "a.mp3", n: 1, baseSamples: 0, phase: 2)
        ).save(noteFolder: importFolder)
        let pending = NoteLayout.pendingDirURL(noteFolder: importFolder)
        try FileManager.default.createDirectory(at: pending, withIntermediateDirectories: true)
        let sidecar = PendingSegment(
            cueIndex: 1, startSec: 0, endSec: 1, speaker: 0, continuation: false)
        try PersistedJSON.encoder().encode(sidecar).write(to: pending.appending(path: "1.json"))
        let idle = relaunchedPipeline(importFolder)
        try await idle.resumePendingTranscription()
        var status = await idle.transcriptionUpdates().makeAsyncIterator()
        #expect(await status.next()?.isComplete == true)
    }

    @Test("the diarizer is held only while a session runs")
    func diarizerHeldOnlyDuringSession() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        let diarizer = FakeDiarizer { _ in .speech(slot: 0) }
        let pipeline = RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: FakeTranscriber(),
            diarizer: diarizer, vad: FakeVad { _ in true })

        try await pipeline.start()
        #expect(diarizer.prepared)
        try await pipeline.ingest(samples: tone(frames: 20))
        try await pipeline.stop()
        #expect(!diarizer.prepared)
        #expect(diarizer.releases == 1)

        // Resuming checks a model out again.
        try await pipeline.start()
        #expect(diarizer.prepared)
        try await pipeline.ingest(samples: tone(frames: 20))
        try await pipeline.stop()
        #expect(diarizer.releases == 2)
    }

    @Test("a start that fails after prepare hands the diarizer back")
    func failedStartReleasesDiarizer() async throws {
        struct VadUnavailable: Error {}
        final class FailingVad: VadStream, @unchecked Sendable {
            func prepare() async throws { throw VadUnavailable() }
            func resetSession() {}
            func addAudio(_ samples: [Float]) async throws -> [Bool] { [] }
        }
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        let diarizer = FakeDiarizer { _ in .silence }
        let pipeline = RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: FakeTranscriber(),
            diarizer: diarizer, vad: FailingVad())

        await #expect(throws: VadUnavailable.self) { try await pipeline.start() }
        #expect(!diarizer.prepared)
        #expect(diarizer.releases == 1)
        #expect(await !pipeline.isRecording)
    }

    @Test("a stop before any audio leaves no session behind, and the next session is session 1")
    func emptySessionLeavesNoTrace() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        let vttURL = noteFolder.appending(path: "transcript.vtt")
        let diarizer = FakeDiarizer { _ in .speech(slot: 0) }
        let pipeline = RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: FakeTranscriber(),
            diarizer: diarizer, vad: FakeVad { _ in true })

        // A capture that never delivered audio (failed start), twice.
        for _ in 0..<2 {
            try await pipeline.start()
            try await pipeline.stop()
        }
        #expect(diarizer.releases == 2)
        let state = NoteRecordingState.current(noteFolder: noteFolder)
        #expect(state.sessionCount == 0)
        #expect(state.activeSession == nil)
        #expect(!FileManager.default.fileExists(atPath: noteFolder.appending(path: "audio.webm").path))
        if let text = try? String(contentsOf: vttURL, encoding: .utf8) {
            #expect(try VTTParser.parse(text).entries.isEmpty)
        }

        // A real session afterwards is session 1, with its own notes.
        try await pipeline.start()
        try await pipeline.ingest(samples: tone(frames: 30))
        try await pipeline.stop()
        let document = try await waitForTranscript(vttURL, entryCount: 3)
        let starts = document.entries.compactMap { entry -> Int? in
            if case .sessionStart(let n, _, _) = entry { return n }
            return nil
        }
        #expect(starts == [1])
        #expect(NoteRecordingState.current(noteFolder: noteFolder).sessionCount == 1)
    }

    @Test("the crash marker is written before the session's first audio reaches audio.webm")
    func sessionCommitsOnFirstAudio() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        let pipeline = RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: FakeTranscriber(),
            diarizer: FakeDiarizer { _ in .speech(slot: 0) }, vad: FakeVad { _ in true })
        try await pipeline.start()
        #expect(NoteRecordingState.current(noteFolder: noteFolder).activeSession == nil)
        try await pipeline.ingest(samples: tone(frames: 1))
        #expect(NoteRecordingState.current(noteFolder: noteFolder).activeSession?.n == 1)
        try await pipeline.stop()
    }

    @Test("a diarizer that fails mid-session degrades to one speaker; the speech is still uploaded")
    func diarizerFailureMidSession() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        // Speech throughout; the diarizer dies on its 5th push (0.4 s in).
        let diarizer = FailingDiarizer(failAtPush: 5) { _ in .speech(slot: 1) }
        let pipeline = RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: FakeTranscriber(),
            diarizer: diarizer, vad: FakeVad { _ in true })
        try await pipeline.start()
        let samples = tone(frames: 100)  // 8 s
        for batch in stride(from: 0, to: samples.count, by: 1280) {
            try await pipeline.ingest(samples: Array(samples[batch..<(batch + 1280)]))
        }
        try await pipeline.stop()
        #expect(diarizer.releases == 1)
        #expect(await !pipeline.isRecording)

        // The whole 8 s is covered by cues, and the session is closed.
        let document = try await waitForTranscript(
            noteFolder.appending(path: "transcript.vtt"), entryCount: 3)
        var covered: TimeInterval = 0
        for case .cue(_, let start, let end, _, _, _) in document.entries {
            covered += end - start
        }
        #expect(abs(covered - 8.0) < 0.01)
        #expect(NoteRecordingState.current(noteFolder: noteFolder).activeSession == nil)

        // The pipeline is free again: a new session starts.
        try await pipeline.start()
        try await pipeline.stop()
    }

    @Test("a diarizer that fails while draining at stop still uploads the staged speech")
    func diarizerFailureAtStop() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        let diarizer = FailingDiarizer(failAtFinish: true) { _ in .speech(slot: 0) }
        let pipeline = RecordingPipeline(
            noteFolderURL: noteFolder, transcriber: FakeTranscriber(),
            diarizer: diarizer, vad: FakeVad { _ in true })
        try await pipeline.start()
        try await pipeline.ingest(samples: tone(frames: 40))  // 3.2 s, all still staged
        try await pipeline.stop()

        let document = try await waitForTranscript(
            noteFolder.appending(path: "transcript.vtt"), entryCount: 3)
        var covered: TimeInterval = 0
        for case .cue(_, let start, let end, _, _, _) in document.entries {
            covered += end - start
        }
        #expect(abs(covered - 3.2) < 0.01)
        #expect(NoteRecordingState.current(noteFolder: noteFolder).sessionCount == 1)
    }

    @Test("re-subscribing to liveUpdates finishes the previous stream")
    func liveUpdatesResubscribeFinishesOldStream() async throws {
        let noteFolder = try makeNoteFolder()
        defer { try? FileManager.default.removeItem(at: noteFolder) }
        let pipeline = RecordingPipeline(
            noteFolderURL: noteFolder,
            transcriber: FakeTranscriber(),
            diarizer: FakeDiarizer { _ in .silence },
            vad: FakeVad { _ in false })

        let first = await pipeline.liveUpdates()
        _ = await pipeline.liveUpdates()

        // The first consumer's iteration must end, not hang forever.
        let firstStreamEnded = await withTaskGroup(of: Bool.self) { group in
            group.addTask {
                for await _ in first {}
                return true
            }
            group.addTask {
                try? await Task.sleep(for: .seconds(2))
                return false
            }
            let winner = await group.next() ?? false
            group.cancelAll()
            return winner
        }
        #expect(firstStreamEnded)
    }
}
