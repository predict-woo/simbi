import AppKit
import Foundation
import Observation
import SimbiKit

/// Owns what the detail pane shows for the sidebar selection
/// (fast-note-switching spec). A click on a different note shows its
/// skeleton in the same frame; its files load off the main thread while a
/// short settle delay lets rapid clicks and held arrow keys coalesce; then
/// the note builds in two stages a run-loop turn apart (everything but the
/// transcript's cue list, then the list), so no single main-thread block
/// holds the sidebar hostage. A rename or move of the open note itself
/// keeps it on screen instead of blanking it.
@MainActor
@Observable
final class NoteOpenCoordinator {
    enum Phase: Equatable {
        /// No note selected: the welcome / "Select a Note" placeholder.
        case none
        /// A different note was clicked: its skeleton shows while it loads.
        case loading(url: URL)
        /// The note's view, built from `snapshot`; the cue list joins in
        /// the second stage.
        case open(url: URL, snapshot: NoteOpenSnapshot, transcriptListReady: Bool)

        var url: URL? {
            switch self {
            case .none: nil
            case .loading(let url), .open(let url, _, _): url
            }
        }
    }

    private(set) var phase: Phase = .none

    /// How long a selection must stay put before its note is built. A
    /// click is usually the final destination; keyboard navigation taps
    /// through notes ~120–200 ms apart, so it waits for a real pause:
    /// otherwise every note passed starts building and the next key press
    /// stalls on that build or its teardown.
    static let clickSettle: Duration = .milliseconds(80)
    static let keyboardSettle: Duration = .milliseconds(250)

    /// Whether `event` (the event being handled when the selection
    /// changed) is a key press: arrow keys and type-select move the
    /// sidebar selection from `keyDown`.
    nonisolated static func isKeyboardDriven(_ event: NSEvent?) -> Bool {
        event?.type == .keyDown
    }

    /// While a navigation key is still held when a keyboard selection's
    /// settle ends, keep waiting in steps of this. Key repeat starts only
    /// after the system's initial delay (often longer than
    /// `keyboardSettle`), so without this the first note of a held-key run
    /// would build and the first repeat would stall on tearing it down.
    static let heldKeyRecheck: Duration = .milliseconds(50)

    /// Whether a key that moves the sidebar selection when held (up/down
    /// arrow, page up/down, home/end) is physically down right now.
    nonisolated static func isNavigationKeyDown() -> Bool {
        let keys: [CGKeyCode] = [126, 125, 116, 121, 115, 119]
        return keys.contains { CGEventSource.keyState(.combinedSessionState, key: $0) }
    }

    /// Whether the selection being opened came from the keyboard.
    private var pendingViaKeyboard = false

    /// The open (or opening) note's file identity: a selection that moves
    /// to a new path with the same identity is a rename/move, not a switch.
    private var openFileIdentifier: Data?

    private let load: @Sendable (URL) async -> NoteOpenSnapshot
    private let settle: @MainActor (Duration) async throws -> Void
    private let nextTurn: @MainActor () async -> Void
    private let navigationKeyHeld: @MainActor () -> Bool

    /// The defaults are production behavior; tests inject gates.
    /// `nextTurn` sleeps a millisecond so the run loop goes idle once
    /// between stages: pending input is handled and a frame is committed.
    init(
        load: @escaping @Sendable (URL) async -> NoteOpenSnapshot = { url in
            await NoteOpenSnapshot.load(noteFolderURL: url)
        },
        settle: @escaping @MainActor (Duration) async throws -> Void = { duration in
            try await Task.sleep(for: duration)
        },
        nextTurn: @escaping @MainActor () async -> Void = {
            try? await Task.sleep(for: .milliseconds(1))
        },
        navigationKeyHeld: @escaping @MainActor () -> Bool = NoteOpenCoordinator
            .isNavigationKeyDown
    ) {
        self.load = load
        self.settle = settle
        self.nextTurn = nextTurn
        self.navigationKeyHeld = navigationKeyHeld
    }

    /// The synchronous half of a selection change: swaps the pane to the
    /// clicked note's skeleton (or to the no-note placeholder) right away.
    /// Called from `.onChange(of: selection)`, inside the click's own
    /// update, so the frame the click produces never shows the previous
    /// note; a `.task(id:)` body only runs after that frame is committed.
    /// Idempotent: `select(_:)` calls it again before doing the async work.
    func beginSelecting(_ node: FileTreeNode?, viaKeyboard: Bool = false) {
        guard let node, node.kind == .note else {
            phase = .none
            openFileIdentifier = nil
            return
        }
        if phase.url == node.url { return }
        if case .open = phase, node.fileIdentifier != nil,
            node.fileIdentifier == openFileIdentifier
        {
            // The open note itself moved: keep it up until it's rebuilt.
            return
        }
        phase = .loading(url: node.url)
        openFileIdentifier = node.fileIdentifier
        pendingViaKeyboard = viaKeyboard
    }

    /// Drives the pane for a new sidebar selection. Called from the pane's
    /// `.task(id:)`, which cancels the previous call on every selection
    /// change; a cancelled call never touches `phase` again.
    func select(_ node: FileTreeNode?) async {
        beginSelecting(node)
        guard let node, node.kind == .note else { return }
        let url = node.url

        switch phase {
        case .open(let openURL, _, true) where openURL == url:
            return
        case .open(let openURL, let snapshot, false) where openURL == url:
            // Stage 2 of an open that was cancelled between stages.
            await nextTurn()
            guard !Task.isCancelled else { return }
            phase = .open(url: url, snapshot: snapshot, transcriptListReady: true)
            return
        case .open:
            // The open note itself moved (`beginSelecting` kept it up):
            // rebuild it at its new path without a skeleton.
            let load = self.load
            let snapshot = await load(url)
            guard !Task.isCancelled else { return }
            phase = .open(url: url, snapshot: snapshot, transcriptListReady: true)
            return
        case .loading(let loadingURL) where loadingURL == url:
            break
        case .loading, .none:
            return
        }

        let load = self.load
        async let loaded = load(url)
        let viaKeyboard = pendingViaKeyboard
        var settled =
            (try? await settle(viaKeyboard ? Self.keyboardSettle : Self.clickSettle)) != nil
        while viaKeyboard, settled, !Task.isCancelled, navigationKeyHeld() {
            settled = (try? await settle(Self.heldKeyRecheck)) != nil
        }
        let snapshot = await loaded
        guard settled, !Task.isCancelled else { return }
        phase = .open(url: url, snapshot: snapshot, transcriptListReady: false)
        await nextTurn()
        guard !Task.isCancelled else { return }
        phase = .open(url: url, snapshot: snapshot, transcriptListReady: true)
    }
}
