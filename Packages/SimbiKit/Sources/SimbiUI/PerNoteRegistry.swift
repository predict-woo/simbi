import Foundation

/// One instance per note folder — the registry behind every controller's
/// `shared(noteFolderURL:)`. Per-note state (a running recording, an
/// in-flight generation) must survive view recreation, so an instance lives
/// until its folder is renamed, moved or trashed (`NoteControllers.retire`).
@MainActor
final class PerNoteRegistry<Value> {
    private var values: [URL: Value] = [:]

    /// The note's instance, created on first use.
    func value(for noteFolderURL: URL, make: (URL) -> Value) -> Value {
        if let existing = values[noteFolderURL] { return existing }
        let value = make(noteFolderURL)
        values[noteFolderURL] = value
        return value
    }

    /// The note's instance if one exists — never creates as a side effect.
    subscript(noteFolderURL: URL) -> Value? {
        values[noteFolderURL]
    }

    /// Every live instance (the any-note-recording aggregate).
    var all: Dictionary<URL, Value>.Values { values.values }

    /// The instances of `folder` itself and of every note inside it.
    func all(in folder: URL) -> [Value] {
        values.filter { Self.contains(folder, $0.key) }.map(\.value)
    }

    /// Like `all(in:)`, and forgets them.
    func removeAll(in folder: URL) -> [Value] {
        let removed = all(in: folder)
        values = values.filter { !Self.contains(folder, $0.key) }
        return removed
    }

    private static func contains(_ folder: URL, _ url: URL) -> Bool {
        let folderPath = folder.standardizedFileURL.path
        let path = url.standardizedFileURL.path
        return path == folderPath || path.hasPrefix(folderPath + "/")
    }
}
