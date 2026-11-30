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

    /// Drives the pane for a new sidebar selection. Called from the root
    /// view's `.task(id:)`, which cancels the previous call on every
    /// selection change; a cancelled call never touches `phase` again.
    func select(_ node: FileTreeNode?) async {
        guard let node, node.kind == .note else {
            phase = .none
            openFileIdentifier = nil
            return
        }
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
        case .open where node.fileIdentifier != nil && node.fileIdentifier == openFileIdentifier:
            // The open note itself moved: keep it up until it's rebuilt.
            let load = self.load
            let snapshot = await load(url)
            guard !Task.isCancelled else { return }
            phase = .open(url: url, snapshot: snapshot, transcriptListReady: true)
            return
        default:
            break
        }

        phase = .loading(url: url)
        openFileIdentifier = node.fileIdentifier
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
