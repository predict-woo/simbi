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

    /// The open (or opening) note's file identity: a selection that moves
    /// to a new path with the same identity is a rename/move, not a switch.
    private var openFileIdentifier: Data?

    private let load: @Sendable (URL) async -> NoteOpenSnapshot
    private let settle: @MainActor () async throws -> Void
    private let nextTurn: @MainActor () async -> Void

    /// The defaults are production behavior; tests inject gates.
    /// `nextTurn` sleeps a millisecond so the run loop goes idle once
    /// between stages: pending input is handled and a frame is committed.
    init(
        load: @escaping @Sendable (URL) async -> NoteOpenSnapshot = { url in
            await NoteOpenSnapshot.load(noteFolderURL: url)
        },
        settle: @escaping @MainActor () async throws -> Void = {
            try await Task.sleep(for: .milliseconds(80))
        },
        nextTurn: @escaping @MainActor () async -> Void = {
            try? await Task.sleep(for: .milliseconds(1))
        }
    ) {
        self.load = load
        self.settle = settle
        self.nextTurn = nextTurn
    }

    /// The synchronous half of a selection change: swaps the pane to the
    /// clicked note's skeleton (or to the no-note placeholder) right away.
    /// Called from `.onChange(of: selection)`, inside the click's own
    /// update, so the frame the click produces never shows the previous
    /// note; a `.task(id:)` body only runs after that frame is committed.
    /// Idempotent: `select(_:)` calls it again before doing the async work.
    func beginSelecting(_ node: FileTreeNode?) {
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
        let settled = (try? await settle()) != nil
        let snapshot = await loaded
        guard settled, !Task.isCancelled else { return }
        phase = .open(url: url, snapshot: snapshot, transcriptListReady: false)
        await nextTurn()
        guard !Task.isCancelled else { return }
        phase = .open(url: url, snapshot: snapshot, transcriptListReady: true)
    }
}
