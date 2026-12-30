import Foundation

public enum NoteOperationError: Error, Equatable {
    /// Note folders never nest inside other note folders.
    case insideNoteFolder
    case alreadyExists(URL)
}

/// Plain file-system operations behind the sidebar's context menu.
public enum NoteOperations {
    /// Creates a note folder: a plain folder plus the empty `note.md`
    /// marker that makes it a note. New notes are pinned to the top of the
    /// parent's sidebar order rather than landing at their alphabetical slot.
    @discardableResult
    public static func createNote(named name: String, in parent: URL) throws -> URL {
        let url = try createFolder(named: name, in: parent)
        try Data().write(to: url.appending(path: FileTreeScanner.noteMarkerName))
        SidebarOrder.prepend(name, in: parent)
        return url
    }

    @discardableResult
    public static func createFolder(named name: String, in parent: URL) throws -> URL {
        guard !isInsideNoteFolder(parent) else { throw NoteOperationError.insideNoteFolder }
        let url = parent.appending(path: name, directoryHint: .isDirectory)
        guard !FileManager.default.fileExists(atPath: url.path) else {
            throw NoteOperationError.alreadyExists(url)
        }
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    /// What the user typed, as a file name: "/" would nest the item and a
    /// leading "." would hide it from the sidebar. Nil when nothing is left.
    public static func fileName(from entered: String) -> String? {
        let name =
            entered
            .replacingOccurrences(of: "/", with: "-")
            .drop { $0 == "." || $0.isWhitespace }
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return name.isEmpty ? nil : name
    }

    @discardableResult
    public static func rename(_ url: URL, to newName: String) throws -> URL {
        let destination = url.deletingLastPathComponent().appending(path: newName)
        // Changing only upper and lower case finds the item itself there.
        guard
            !FileManager.default.fileExists(atPath: destination.path)
                || isSameItem(url, destination)
        else {
            throw NoteOperationError.alreadyExists(destination)
        }
        try FileManager.default.moveItem(at: url, to: destination)
        return destination.standardizedFileURL
    }

    private static func isSameItem(_ a: URL, _ b: URL) -> Bool {
        func identifier(_ url: URL) -> Data? {
            try? url.resourceValues(forKeys: [.fileResourceIdentifierKey])
                .fileResourceIdentifier as? Data
        }
        return identifier(a).map { $0 == identifier(b) } ?? false
    }

    public static func trash(_ url: URL) throws {
        try FileManager.default.trashItem(at: url, resultingItemURL: nil)
    }

    /// True if `url` or any ancestor is itself a note folder.
    public static func isInsideNoteFolder(_ url: URL) -> Bool {
        var current = url.standardizedFileURL
        while current.pathComponents.count > 1 {
            if FileTreeScanner.isNoteFolder(current) { return true }
            current = current.deletingLastPathComponent()
        }
        return false
    }

    /// "report.pdf", "report 2.pdf", … — first file name not taken in
    /// `directory`. Imports never overwrite (originals are
    /// copied, untouched).
    public static func availableFileName(_ proposed: String, in directory: URL) -> String {
        let stem = (proposed as NSString).deletingPathExtension
        let ext = (proposed as NSString).pathExtension
        var candidate = proposed
        var counter = 2
        while FileManager.default.fileExists(atPath: directory.appending(path: candidate).path) {
            candidate = ext.isEmpty ? "\(stem) \(counter)" : "\(stem) \(counter).\(ext)"
            counter += 1
        }
        return candidate
    }

    /// "Name", "Name 2", … — first folder name not taken in `parent`.
    /// Unlike `availableFileName`, dots are not treated as extensions
    /// ("Meeting 7.18" counts up to "Meeting 7.18 2").
    public static func availableName(_ proposed: String, in parent: URL) -> String {
        var candidate = proposed
        var counter = 2
        while FileManager.default.fileExists(atPath: parent.appending(path: candidate).path) {
            candidate = "\(proposed) \(counter)"
            counter += 1
        }
        return candidate
    }

    /// "New Note", "New Note 2", … — first name not taken in `parent`.
    /// Deliberately generic so `isDefaultNoteName` can tell "never renamed"
    /// apart from a title someone chose.
    public static func availableNoteName(in parent: URL) -> String {
        availableName("New Note", in: parent)
    }

    /// True exactly for the names `availableNoteName` produces — the
    /// auto-titler renames only notes whose title is still this default.
    public static func isDefaultNoteName(_ name: String) -> Bool {
        name.wholeMatch(of: /New Note( [0-9]+)?/) != nil
    }
}
