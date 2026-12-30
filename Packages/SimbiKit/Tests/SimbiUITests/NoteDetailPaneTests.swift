import AppKit
import SimbiKit
import SwiftUI
import Testing

@testable import SimbiUI

/// The detail pane's contract with a sidebar click:
/// the frame the click produces already shows the clicked note's
/// skeleton; the previous note never survives into it.
@MainActor
@Suite("Note detail pane")
struct NoteDetailPaneTests {
    /// Runs `body` after every Core Animation commit on the main run loop
    /// (order past CA's commit observer), i.e. once per frame shown.
    private final class AfterCommit {
        private var observer: CFRunLoopObserver?

        init(_ body: @escaping () -> Void) {
            observer = CFRunLoopObserverCreateWithHandler(
                nil, CFRunLoopActivity.beforeWaiting.rawValue, true, CFIndex.max
            ) { _, _ in body() }
            CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
        }

        func stop() {
            if let observer { CFRunLoopRemoveObserver(CFRunLoopGetMain(), observer, .commonModes) }
        }
    }

    private func until(_ condition: () -> Bool) async {
        for _ in 0..<300 where !condition() {
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    /// Renders `view` at 900×600 in dark appearance and returns the RGBA
    /// of the pixel at `point` (top-left origin).
    private func pixel(of view: some View, at point: CGPoint) -> [CGFloat] {
        let size = NSSize(width: 900, height: 600)
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.appearance = NSAppearance(named: .darkAqua)
        let host = NSHostingView(rootView: view.frame(width: size.width, height: size.height))
        window.contentView = host
        window.orderFront(nil)
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return [] }
        host.cacheDisplay(in: host.bounds, to: rep)
        let scale = CGFloat(rep.pixelsWide) / size.width
        guard
            let color = rep.colorAt(x: Int(point.x * scale), y: Int(point.y * scale))?
                .usingColorSpace(.sRGB)
        else { return [] }
        return [color.redComponent, color.greenComponent, color.blueComponent, color.alphaComponent]
    }

    private func close(_ lhs: [CGFloat], _ rhs: [CGFloat]) -> Bool {
        lhs.count == rhs.count && zip(lhs, rhs).allSatisfy { abs($0 - $1) < 0.02 }
    }

    @Test("the skeleton's transcript pane has the real pane's surface")
    func skeletonTranscriptPaneMatchesRealSurface() {
        let center = CGPoint(x: 450, y: 300)
        let surface = pixel(of: Color.clear.background(.background.secondary), at: center)
        let blank = pixel(of: Color.clear, at: center)
        // Control: the sampling can tell the surface from no surface.
        #expect(!close(surface, blank))

        // Bottom of the right pane: below the placeholder rows, so only
        // the pane's surface is there.
        let loading = NoteView(noteFolderURL: URL(filePath: "/tmp/Note"), session: nil)
        let rightPane = pixel(of: loading, at: CGPoint(x: 860, y: 580))

        #expect(close(rightPane, surface))
    }

    @Test("a click's own frame shows the clicked note's skeleton, not the previous note")
    func skeletonLandsInTheClicksFrame() async throws {
        let root = FileManager.default.temporaryDirectory
            .appending(path: "simbi-pane-\(UUID().uuidString)", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        _ = try NoteOperations.createNote(named: "Alpha", in: root)
        _ = try NoteOperations.createNote(named: "Beta", in: root)
        let model = FileTreeModel(home: SimbiHome(rootURL: root))
        model.refresh()
        let alpha = try #require(model.nodes.first { $0.name == "Alpha" })
        let beta = try #require(model.nodes.first { $0.name == "Beta" })
        let opener = NoteOpenCoordinator()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 600),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = NSHostingView(
            rootView: NoteDetailPane(opener: opener, model: model).frame(width: 900, height: 600))
        window.orderFront(nil)

        model.selection = alpha.url
        await until {
            if case .open(alpha.url, _, true) = opener.phase { return true }
            return false
        }
        try await Task.sleep(for: .milliseconds(100))
        let showsEditor = {
            window.contentView?.firstDescendant { ($0 as? NSTextView)?.isEditable == true } != nil
        }
        #expect(showsEditor())

        var frames: [Bool] = []
        let recorder = AfterCommit { frames.append(showsEditor()) }
        model.selection = beta.url
        try await Task.sleep(for: .milliseconds(30))
        recorder.stop()

        #expect(frames.first == false)
    }
}
