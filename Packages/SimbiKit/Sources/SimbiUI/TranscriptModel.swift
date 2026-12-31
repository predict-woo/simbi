import Foundation
import Observation
import SimbiKit

/// A parsed transcript in the shape the list shows it, computed along with
/// the parse so the main thread never walks a long meeting.
struct TranscriptContent: Equatable, Sendable {
    struct Row: Equatable, Identifiable, Sendable {
        /// The entry's index in the document.
        let id: Int
        let entry: VTTEntry
        /// The speaker's place on the color wheel.
        let speakerSlot: Int
    }

    /// Every entry that shows; a session's end has no row.
    let rows: [Row]

    init(_ document: VTTDocument) {
        var speakers = Set<String>()
        for case .cue(_, _, _, let speaker, _, _) in document.entries { speakers.insert(speaker) }
        let slots = Design.speakerSlots(names: speakers)
        rows = document.entries.enumerated().compactMap { index, entry in
            switch entry {
            case .sessionEnd: nil
            case .cue(_, _, _, let speaker, _, _):
                Row(id: index, entry: entry, speakerSlot: slots[speaker] ?? 0)
            case .gap, .sessionStart: Row(id: index, entry: entry, speakerSlot: 0)
            }
        }
    }

    /// The row of the cue being spoken at `position`; nil inside a gap.
    func row(at position: TimeInterval) -> Int? {
        rows.first { row in
            guard case .cue(_, let start, let end, _, _, _) = row.entry else { return false }
            return position >= start && position < end
        }?.id
    }

    /// The row a `[[12:34]]` citation points at.
    func row(citedAt seconds: TimeInterval) -> Int? {
        TimestampLink.cueEntryIndex(for: seconds, in: rows.map(\.entry)).map { rows[$0].id }
    }
}

/// Watches and re-parses `transcript.vtt` on every file change.
/// The parser is strict: on a malformed file the last good render is kept
/// and a "temporarily invalid" badge shows.
@MainActor
@Observable
final class TranscriptModel {
    enum Contents: Equatable, Sendable {
        case missing
        case invalid
        case transcript(TranscriptContent)

        nonisolated static func read(at url: URL) -> Contents {
            guard let text = try? String(contentsOf: url, encoding: .utf8) else { return .missing }
            guard let document = try? VTTParser.parse(text) else { return .invalid }
            return .transcript(TranscriptContent(document))
        }
    }

    /// The transcript as parsed off the main thread at note open
    /// (`NoteOpenSnapshot`), plus the file stamp it was read at.
    struct Preload: Equatable, Sendable {
        let contents: Contents
        let stamp: FileStamp?

        /// Stamp first, then contents, like `FileFollower`.
        nonisolated static func read(noteFolderURL: URL) -> Preload {
            let url = VTT.fileURL(noteFolder: noteFolderURL)
            let stamp = FileStamp.current(at: url)
            return Preload(contents: .read(at: url), stamp: stamp)
        }
    }

    private(set) var content: TranscriptContent?
    private(set) var isInvalid = false

    private var follower: FileFollower<Contents>?
    private var watcher: FileTreeWatcher?

    /// Starts from the transcript parsed at note open; a change since then
    /// (a live recording appending cues) follows right behind it.
    init(noteFolderURL: URL, preloaded: Preload) {
        apply(preloaded.contents)
        follower = FileFollower(
            url: VTT.fileURL(noteFolder: noteFolderURL), stamp: preloaded.stamp,
            read: { .read(at: $0) }, apply: { [weak self] in self?.apply($0) })
        // Watch the note folder (the file may not exist yet at note-open).
        watcher = FileTreeWatcher.observing(url: noteFolderURL) { [weak self] in
            self?.refresh()
        }
        refresh()
    }

    func refresh() {
        follower?.refresh()
    }

    private func apply(_ contents: Contents) {
        switch contents {
        case .missing:
            content = nil
            isInvalid = false
        case .invalid:
            // Keep the last good render (a mid-append read can be partial).
            isInvalid = true
        case .transcript(let transcript):
            content = transcript
            isInvalid = false
        }
    }
}
