import AppKit
import SimbiKit
import SwiftUI
import Testing

@testable import SimbiUI

extension NoteOpenSnapshot {
    static let empty = NoteOpenSnapshot(
        note: .init(contents: .missing, stamp: nil),
        summary: .init(contents: .missing, stamp: nil),
        transcript: .init(contents: .missing, stamp: nil))
}

/// The open flow behind a sidebar click:
/// skeleton at once, then settle + off-main load, stage 1, one run-loop
/// turn, stage 2; rapid clicks build only the last note; a rename of the
/// open note never blanks it.
@MainActor
@Suite("Note open coordinator")
struct NoteOpenCoordinatorTests {
    /// A hand-released barrier for the coordinator's async seams.
    @MainActor
    final class Gate {
        private var isOpen = false
        private var waiters: [CheckedContinuation<Void, Never>] = []

        func wait() async {
            if isOpen { return }
            await withCheckedContinuation { waiters.append($0) }
        }

        func open() {
            isOpen = true
            waiters.forEach { $0.resume() }
            waiters = []
        }
    }

    actor LoadLog {
        private(set) var urls: [URL] = []
        func record(_ url: URL) { urls.append(url) }
    }

    private static func node(
        _ name: String, id: UInt8, kind: FileTreeNode.Kind = .note
    ) -> FileTreeNode {
        FileTreeNode(
            url: URL(filePath: "/tmp/simbi-coordinator/\(name)", directoryHint: .isDirectory),
            name: name, kind: kind, fileIdentifier: Data([id]),
            children: kind == .folder ? [] : nil)
    }

    private let a = Self.node("A", id: 1)
    private let b = Self.node("B", id: 2)
    private let c = Self.node("C", id: 3)

    private func until(_ condition: () async -> Bool) async {
        for _ in 0..<1000 {
            if await condition() { return }
            try? await Task.sleep(for: .milliseconds(1))
        }
    }

    private func immediate(_ log: LoadLog) -> @Sendable (URL) async -> NoteOpenSnapshot {
        { url in
            await log.record(url)
            return .empty
        }
    }

    @Test("a click shows the clicked note's skeleton at once")
    func clickShowsSkeletonImmediately() async {
        let loadGate = Gate()
        let log = LoadLog()
        let coordinator = NoteOpenCoordinator(
            load: { url in
                await log.record(url)
                await loadGate.wait()
                return .empty
            },
            settle: { _ in }, nextTurn: {})

        let task = Task { await coordinator.select(a) }
        await Task.yield()

        #expect(coordinator.phase == .loading(url: a.url))
        loadGate.open()
        await task.value
    }

    @Test("a note opens in two stages, the cue list a turn after the rest")
    func noteOpensInTwoStages() async {
        let turnGate = Gate()
        let coordinator = NoteOpenCoordinator(
            load: immediate(LoadLog()), settle: { _ in }, nextTurn: { await turnGate.wait() })

        let task = Task { await coordinator.select(a) }
        await until { coordinator.phase != .loading(url: a.url) && coordinator.phase != .none }

        #expect(coordinator.phase == .open(url: a.url, snapshot: .empty, transcriptListReady: false))
        turnGate.open()
        await task.value
        #expect(coordinator.phase == .open(url: a.url, snapshot: .empty, transcriptListReady: true))
    }

    @Test("the settle delay holds the build even when loading is instant")
    func settleDelayHoldsBuildEvenWhenLoadIsFast() async {
        let settleGate = Gate()
        let log = LoadLog()
        let coordinator = NoteOpenCoordinator(
            load: immediate(log), settle: { _ in await settleGate.wait() }, nextTurn: {})

        let task = Task { await coordinator.select(a) }
        await until { await log.urls == [a.url] }
        try? await Task.sleep(for: .milliseconds(20))

        #expect(coordinator.phase == .loading(url: a.url))
        settleGate.open()
        await task.value
        #expect(coordinator.phase == .open(url: a.url, snapshot: .empty, transcriptListReady: true))
    }

    @Test("rapid selections build only the last note")
    func rapidSelectionsBuildOnlyTheLast() async {
        let settleGate = Gate()
        var builds: [NoteOpenCoordinator.Phase] = []
        weak var opened: NoteOpenCoordinator?
        let coordinator = NoteOpenCoordinator(
            load: immediate(LoadLog()), settle: { _ in await settleGate.wait() },
            nextTurn: { if let phase = opened?.phase { builds.append(phase) } })
        opened = coordinator

        let first = Task { await coordinator.select(a) }
        await Task.yield()
        first.cancel()
        let second = Task { await coordinator.select(b) }
        await Task.yield()
        second.cancel()
        let last = Task { await coordinator.select(c) }
        await Task.yield()
        settleGate.open()
        await first.value
        await second.value
        await last.value

        #expect(builds == [.open(url: c.url, snapshot: .empty, transcriptListReady: false)])
        #expect(coordinator.phase == .open(url: c.url, snapshot: .empty, transcriptListReady: true))
    }

    @Test("a click between the two stages skips the first note's second stage")
    func cancelBetweenStagesSkipsStage2() async {
        let turnGate = Gate()
        let loadGateB = Gate()
        let coordinator = NoteOpenCoordinator(
            load: { url in
                if url.lastPathComponent == "B" { await loadGateB.wait() }
                return .empty
            },
            settle: { _ in }, nextTurn: { await turnGate.wait() })

        let first = Task { await coordinator.select(a) }
        await until {
            coordinator.phase == .open(url: a.url, snapshot: .empty, transcriptListReady: false)
        }
        first.cancel()
        let second = Task { await coordinator.select(b) }
        await Task.yield()
        turnGate.open()
        await first.value

        #expect(coordinator.phase == .loading(url: b.url))
        loadGateB.open()
        await second.value
    }

    @Test("renaming the open note keeps it on screen instead of a skeleton")
    func renameOfOpenNoteSkipsSkeleton() async {
        let renameGate = Gate()
        let renamed = FileTreeNode(
            url: URL(filePath: "/tmp/simbi-coordinator/A renamed", directoryHint: .isDirectory),
            name: "A renamed", kind: .note, fileIdentifier: Data([1]), children: nil)
        let coordinator = NoteOpenCoordinator(
            load: { url in
                if url == renamed.url { await renameGate.wait() }
                return .empty
            },
            settle: { _ in }, nextTurn: {})
        await coordinator.select(a)

        let task = Task { await coordinator.select(renamed) }
        await Task.yield()

        #expect(coordinator.phase == .open(url: a.url, snapshot: .empty, transcriptListReady: true))
        renameGate.open()
        await task.value
        #expect(
            coordinator.phase == .open(url: renamed.url, snapshot: .empty, transcriptListReady: true))
    }

    @Test("selecting a folder or nothing closes the note")
    func nonNoteSelectionCloses() async {
        let coordinator = NoteOpenCoordinator(load: immediate(LoadLog()), settle: { _ in }, nextTurn: {})
        await coordinator.select(a)

        await coordinator.select(Self.node("Folder", id: 9, kind: .folder))
        #expect(coordinator.phase == .none)

        await coordinator.select(a)
        await coordinator.select(nil)
        #expect(coordinator.phase == .none)
    }

    @Test("reselecting the open note doesn't reload it")
    func reselectingOpenNoteIsNoOp() async {
        let log = LoadLog()
        let coordinator = NoteOpenCoordinator(load: immediate(log), settle: { _ in }, nextTurn: {})
        await coordinator.select(a)

        await coordinator.select(a)

        #expect(await log.urls == [a.url])
    }

    @Test("reselecting a note whose open was cancelled finishes opening it")
    func reselectingAfterCancelledOpenFinishes() async {
        let firstLoad = Gate()
        let log = LoadLog()
        let coordinator = NoteOpenCoordinator(
            load: { url in
                let isFirst = await log.urls.isEmpty
                await log.record(url)
                if isFirst { await firstLoad.wait() }
                return .empty
            },
            settle: { _ in }, nextTurn: {})

        let cancelled = Task { await coordinator.select(a) }
        await until { await log.urls == [a.url] }
        cancelled.cancel()
        firstLoad.open()
        await cancelled.value
        #expect(coordinator.phase == .loading(url: a.url))

        await coordinator.select(a)

        #expect(coordinator.phase == .open(url: a.url, snapshot: .empty, transcriptListReady: true))
    }

    @Test("a keyboard-driven selection waits longer before building")
    func keyboardSelectionSettlesLonger() async {
        var settles: [Duration] = []
        let coordinator = NoteOpenCoordinator(
            load: immediate(LoadLog()), settle: { settles.append($0) }, nextTurn: {})

        coordinator.beginSelecting(a, viaKeyboard: true)
        await coordinator.select(a)

        #expect(settles == [NoteOpenCoordinator.keyboardSettle])
    }

    @Test("a click after keyboard navigation gets the short settle again")
    func clickAfterKeyboardSettlesShort() async {
        var settles: [Duration] = []
        let coordinator = NoteOpenCoordinator(
            load: immediate(LoadLog()), settle: { settles.append($0) }, nextTurn: {})
        coordinator.beginSelecting(a, viaKeyboard: true)
        await coordinator.select(a)

        coordinator.beginSelecting(b)
        await coordinator.select(b)

        #expect(settles == [NoteOpenCoordinator.keyboardSettle, NoteOpenCoordinator.clickSettle])
    }

    @Test("a held arrow key keeps a keyboard selection waiting until it's released")
    func heldKeyKeepsWaiting() async {
        var settles: [Duration] = []
        var held = [true, true, false]
        let coordinator = NoteOpenCoordinator(
            load: immediate(LoadLog()), settle: { settles.append($0) }, nextTurn: {},
            navigationKeyHeld: { held.isEmpty ? false : held.removeFirst() })

        coordinator.beginSelecting(a, viaKeyboard: true)
        await coordinator.select(a)

        #expect(
            settles == [
                NoteOpenCoordinator.keyboardSettle, NoteOpenCoordinator.heldKeyRecheck,
                NoteOpenCoordinator.heldKeyRecheck,
            ])
        #expect(coordinator.phase == .open(url: a.url, snapshot: .empty, transcriptListReady: true))
    }

    @Test("a click never waits on held keys")
    func clickIgnoresHeldKeys() async {
        var settles: [Duration] = []
        let coordinator = NoteOpenCoordinator(
            load: immediate(LoadLog()), settle: { settles.append($0) }, nextTurn: {},
            navigationKeyHeld: { true })

        coordinator.beginSelecting(a)
        await coordinator.select(a)

        #expect(settles == [NoteOpenCoordinator.clickSettle])
    }

    @Test("only key events count as keyboard-driven")
    func isKeyboardDrivenRecognizesKeyEvents() {
        let key = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
            context: nil, characters: "\u{F701}", charactersIgnoringModifiers: "\u{F701}",
            isARepeat: false, keyCode: 125)
        let click = NSEvent.mouseEvent(
            with: .leftMouseDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
            context: nil, eventNumber: 0, clickCount: 1, pressure: 1)

        #expect(NoteOpenCoordinator.isKeyboardDriven(key))
        #expect(!NoteOpenCoordinator.isKeyboardDriven(click))
        #expect(!NoteOpenCoordinator.isKeyboardDriven(nil))
    }

    @Test("switching away from a note saves its unsaved edits")
    func switchingAwayFlushesUnsavedEdits() async throws {
        let root = FileManager.default.temporaryDirectory
            .appending(path: "simbi-switch-\(UUID().uuidString)", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let noteA = try NoteOperations.createNote(named: "Alpha", in: root)
        _ = try NoteOperations.createNote(named: "Beta", in: root)
        let model = FileTreeModel(home: SimbiHome(rootURL: root))
        model.refresh()
        let nodeA = try #require(model.nodes.first { $0.name == "Alpha" })
        let nodeB = try #require(model.nodes.first { $0.name == "Beta" })
        let opener = NoteOpenCoordinator()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 600),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = NSHostingView(
            rootView: NoteDetailPane(opener: opener, model: model).frame(width: 900, height: 600))
        window.orderFront(nil)

        await opener.select(nodeA)
        try await Task.sleep(for: .milliseconds(500))
        let editor = try #require(
            window.contentView?.firstDescendant { ($0 as? NSTextView)?.isEditable == true }
                as? NSTextView)
        editor.insertText("edit", replacementRange: NSRange(location: 0, length: 0))
        try await Task.sleep(for: .milliseconds(50))

        // Well inside the editor's 500 ms autosave debounce: only the save
        // the outgoing note does as it leaves can have written the file.
        await opener.select(nodeB)
        try await Task.sleep(for: .milliseconds(150))

        let saved = try String(
            contentsOf: noteA.appending(path: FileTreeScanner.noteMarkerName), encoding: .utf8)
        #expect(saved.contains("edit"))
    }
}
