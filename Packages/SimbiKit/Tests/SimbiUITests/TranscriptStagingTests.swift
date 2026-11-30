import AppKit
import SimbiKit
import SwiftUI
import Testing

@testable import SimbiUI

/// A note builds in two stages: the transcript's cue list (one row per cue,
/// the costliest piece on long meetings) arrives a run-loop turn after the
/// rest, with skeleton rows in its place until then.
@MainActor
@Suite("Transcript staging")
struct TranscriptStagingTests {
    private func makeNote() throws -> URL {
        let folder = FileManager.default.temporaryDirectory
            .appending(path: "simbi-staging-\(UUID().uuidString)", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var vtt = "WEBVTT\n\n"
        for n in 1...3 {
            vtt += "\(n)\n00:00:0\(n).000 --> 00:00:0\(n).500\n<v Speaker 1>line \(n)\n\n"
        }
        try vtt.write(to: VTT.fileURL(noteFolder: folder), atomically: true, encoding: .utf8)
        return folder
    }

    /// Hosts the view, lets SwiftUI settle, and reports whether a table
    /// view (SwiftUI's macOS `List` backing) exists in the hierarchy.
    private func hostsTable(_ view: some View) -> Bool {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 400),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = NSHostingView(rootView: view.frame(width: 400, height: 400))
        window.orderFront(nil)
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        return window.contentView.flatMap { $0.firstDescendant { $0 is NSTableView } } != nil
    }

    @Test("the cue list is deferred until the note says it's ready")
    func transcriptListIsDeferredUntilReady() throws {
        let folder = try makeNote()
        defer { try? FileManager.default.removeItem(at: folder) }
        let preload = TranscriptModel.Preload.read(noteFolderURL: folder)

        let notReady = hostsTable(
            TranscriptView(
                model: TranscriptModel(noteFolderURL: folder, preloaded: preload),
                listReady: false))
        let ready = hostsTable(
            TranscriptView(
                model: TranscriptModel(noteFolderURL: folder, preloaded: preload),
                listReady: true))

        #expect(!notReady)
        #expect(ready)
    }
}
