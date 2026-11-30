import Foundation
import SimbiKit

/// A file's identity for "did it change since I read it?": modification
/// date and size. Cheap (one stat), so a model handed a snapshot read off
/// the main thread can confirm the snapshot is still current.
struct FileStamp: Equatable, Sendable {
    let modifiedAt: Date?
    let size: UInt64?

    /// The file's current stamp, or nil when it doesn't exist.
    nonisolated static func current(at url: URL) -> FileStamp? {
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path)
        else { return nil }
        return FileStamp(
            modifiedAt: attributes[.modificationDate] as? Date,
            size: (attributes[.size] as? NSNumber)?.uint64Value)
    }
}

/// Everything a note's editors and transcript read from disk when the note
/// opens, read in one go off the main thread so a sidebar click never waits
/// on file I/O or the VTT parse. Each part carries the stamp it was read
/// at; a model whose file changed since then reads the disk instead.
struct NoteOpenSnapshot: Equatable, Sendable {
    let note: AutosavingDocument.Preload
    let summary: AutosavingDocument.Preload
    let transcript: TranscriptModel.Preload

    /// Reads synchronously on the calling thread.
    nonisolated static func read(noteFolderURL: URL) -> NoteOpenSnapshot {
        NoteOpenSnapshot(
            note: .read(at: noteFolderURL.appending(path: FileTreeScanner.noteMarkerName)),
            summary: .read(at: NoteLayout.summaryURL(noteFolder: noteFolderURL)),
            transcript: .read(noteFolderURL: noteFolderURL))
    }

    /// Reads off the main thread.
    nonisolated static func load(noteFolderURL: URL) async -> NoteOpenSnapshot {
        await Task.detached(priority: .userInitiated) {
            read(noteFolderURL: noteFolderURL)
        }.value
    }
}
