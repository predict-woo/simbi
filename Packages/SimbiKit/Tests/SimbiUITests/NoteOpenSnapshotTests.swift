import Foundation
import SimbiKit
import Testing

@testable import SimbiUI

/// Opening a note reads its files off the main thread into a snapshot the
/// editors and transcript start from; a file that changed after the read
/// (a live recording appending cues) must win over the snapshot.
@Suite("Note open snapshot")
struct NoteOpenSnapshotTests {
    private static func makeNote() throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-snapshot-\(UUID().uuidString)", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    private static func vtt(cues: Int) -> String {
        var text = "WEBVTT\n\n"
        for n in 1...cues {
            text += "\(n)\n00:00:0\(n).000 --> 00:00:0\(n).500\n<v Speaker 1>line \(n)\n\n"
        }
        return text
    }

    private static func rowCount(_ preload: TranscriptModel.Preload) -> Int? {
        guard case .transcript(let content) = preload.contents else { return nil }
        return content.rows.count
    }

    private static func write(_ text: String, to url: URL) throws {
        try text.write(to: url, atomically: true, encoding: .utf8)
    }

    private static func noteURL(_ folder: URL) -> URL {
        folder.appending(path: FileTreeScanner.noteMarkerName)
    }

    @Test("loads note, summary, and transcript")
    func loadsNoteSummaryAndTranscript() async throws {
        let folder = try Self.makeNote()
        defer { try? FileManager.default.removeItem(at: folder) }
        try Self.write("Hello", to: Self.noteURL(folder))
        try Self.write("Sum", to: NoteLayout.summaryURL(noteFolder: folder))
        try Self.write(Self.vtt(cues: 1), to: VTT.fileURL(noteFolder: folder))

        let snapshot = await NoteOpenSnapshot.load(noteFolderURL: folder)

        #expect(snapshot.note.contents == .contents("Hello"))
        #expect(snapshot.summary.contents == .contents("Sum"))
        #expect(Self.rowCount(snapshot.transcript) == 1)
    }

    @Test("missing files load as missing")
    func missingFilesLoadAsMissing() async throws {
        let folder = try Self.makeNote()
        defer { try? FileManager.default.removeItem(at: folder) }

        let snapshot = await NoteOpenSnapshot.load(noteFolderURL: folder)

        #expect(snapshot.note.contents == .missing)
        #expect(snapshot.note.stamp == nil)
        #expect(snapshot.summary.contents == .missing)
        #expect(snapshot.transcript.contents == .missing)
    }

    @Test("an unparseable transcript is reported, not shown as no transcript")
    @MainActor
    func invalidTranscriptIsReported() async throws {
        let folder = try Self.makeNote()
        defer { try? FileManager.default.removeItem(at: folder) }
        try Self.write("not a transcript", to: VTT.fileURL(noteFolder: folder))

        let snapshot = await NoteOpenSnapshot.load(noteFolderURL: folder)

        #expect(snapshot.transcript.contents == .invalid)
        #expect(TranscriptModel(noteFolderURL: folder, preloaded: snapshot.transcript).isInvalid)
    }

    @Test("a preloaded document starts from the snapshot text")
    @MainActor
    func preloadedDocumentUsesSnapshotText() async throws {
        let folder = try Self.makeNote()
        defer { try? FileManager.default.removeItem(at: folder) }
        try Self.write("Hello", to: Self.noteURL(folder))
        let snapshot = await NoteOpenSnapshot.load(noteFolderURL: folder)

        let document = AutosavingDocument(fileURL: Self.noteURL(folder), preloaded: snapshot.note)

        #expect(document.text == "Hello")
        #expect(!document.hasConflict)
    }

    @Test("a document whose file changed after the snapshot reads the disk")
    @MainActor
    func stalePreloadFallsBackToDisk() async throws {
        let folder = try Self.makeNote()
        defer { try? FileManager.default.removeItem(at: folder) }
        try Self.write("Hello", to: Self.noteURL(folder))
        let snapshot = await NoteOpenSnapshot.load(noteFolderURL: folder)
        try Self.write("Changed text", to: Self.noteURL(folder))

        let document = AutosavingDocument(fileURL: Self.noteURL(folder), preloaded: snapshot.note)

        #expect(document.text == "Changed text")
    }

    @Test("a preloaded transcript model starts from the snapshot")
    @MainActor
    func preloadedTranscriptModelUsesSnapshot() async throws {
        let folder = try Self.makeNote()
        defer { try? FileManager.default.removeItem(at: folder) }
        try Self.write(Self.vtt(cues: 2), to: VTT.fileURL(noteFolder: folder))
        let snapshot = await NoteOpenSnapshot.load(noteFolderURL: folder)

        let model = TranscriptModel(noteFolderURL: folder, preloaded: snapshot.transcript)

        #expect(model.content?.rows.count == 2)
    }

    @Test("a transcript appended after the snapshot is not lost")
    @MainActor
    func staleTranscriptPreloadFallsBackToDisk() async throws {
        let folder = try Self.makeNote()
        defer { try? FileManager.default.removeItem(at: folder) }
        try Self.write(Self.vtt(cues: 1), to: VTT.fileURL(noteFolder: folder))
        let snapshot = await NoteOpenSnapshot.load(noteFolderURL: folder)
        try Self.write(Self.vtt(cues: 2), to: VTT.fileURL(noteFolder: folder))

        let model = TranscriptModel(noteFolderURL: folder, preloaded: snapshot.transcript)

        try await eventually { model.content?.rows.count == 2 }
    }
}
