import AppKit
import Foundation
import Observation
import SimbiKit

/// Sidebar state: the scanned tree, the selection, and the FSEvents-driven
/// live refresh. All mutation happens on the main actor; the watcher's
/// background callbacks arrive via an `AsyncStream`.
@MainActor
@Observable
public final class FileTreeModel {
    public let home: SimbiHome
    public private(set) var nodes: [FileTreeNode] = []
    public var selection: URL? {
        didSet {
            guard selection != oldValue else { return }
            selectionViaKeyboard = nextSelectionViaKeyboard
            selectedFileIdentifier = selection.flatMap {
                FileTreeNode.find($0, in: nodes)?.fileIdentifier ?? Self.fileIdentifier(at: $0)
            }
        }
    }
    public private(set) var bootstrapError: Error?
    /// What a sidebar action couldn't do, for the alert; nil once dismissed.
    var failure: Failure?

    struct Failure: Equatable {
        let title: String
        let message: String
    }

    /// Whether the current selection came from a key press in the sidebar
    /// (arrow keys, type-select), so the note view can wait for a pause
    /// before building it. Only `selectFromSidebar` sets it; any selection
    /// made in code (a new note, a rename) clears it. AppKit's
    /// `currentEvent` can't be asked later: it stays the last event
    /// received, e.g. the Return that confirmed the New Note prompt.
    public private(set) var selectionViaKeyboard = false
    private var nextSelectionViaKeyboard = false

    /// The sidebar's selection binding: called inside the outline view's
    /// own key or mouse handling, where the event origin is known.
    public func selectFromSidebar(_ url: URL?, viaKeyboard: Bool) {
        nextSelectionViaKeyboard = viaKeyboard
        selection = url
        nextSelectionViaKeyboard = false
    }

    private var watcher: FileTreeWatcher?
    private var selectedFileIdentifier: Data?
    /// Bumped by every scan; a background scan that was overtaken is dropped.
    private var scanCount = 0
    private var scanning = false
    private var scanAgain = false

    public init(home: SimbiHome = SimbiHome()) {
        self.home = home
    }

    public var selectedNode: FileTreeNode? {
        selection.flatMap { FileTreeNode.find($0, in: nodes) }
    }

    /// Bootstraps the notes folder, scans it, and starts watching for
    /// changes. Called again to retry after a `bootstrapError`.
    public func start() {
        do {
            try home.bootstrap()
            bootstrapError = nil
        } catch {
            bootstrapError = error
            Log.files.error("bootstrapping \(home.rootURL.path) failed: \(error)")
        }
        refresh()

        watcher = FileTreeWatcher.observing(url: home.rootURL) { [weak self] in
            self?.refreshInBackground()
        }
    }

    /// The watcher's refresh. It fires for every file in every note, several
    /// times a second during a recording, so the scan stays off the main
    /// thread.
    private func refreshInBackground() {
        guard !scanning else {
            scanAgain = true
            return
        }
        scanning = true
        scanCount += 1
        let started = scanCount
        Task { [weak self, root = home.rootURL] in
            let scanned = await Task.detached(priority: .userInitiated) {
                FileTreeScanner.scan(root: root)
            }.value
            guard let self else { return }
            scanning = false
            if started == scanCount { adopt(scanned) }
            if scanAgain {
                scanAgain = false
                refreshInBackground()
            }
        }
    }

    public func refresh() {
        scanCount += 1
        adopt(FileTreeScanner.scan(root: home.rootURL))
    }

    private func adopt(_ scanned: [FileTreeNode]) {
        if nodes != scanned { nodes = scanned }
        if let selection, let node = FileTreeNode.find(selection, in: nodes) {
            selectedFileIdentifier = node.fileIdentifier
            return
        }
        if let selectedFileIdentifier,
            let moved = FileTreeNode.find(fileIdentifier: selectedFileIdentifier, in: nodes)
        {
            // Renamed or moved outside Simbi.
            if let selection, NoteControllers.busyReason(in: selection) == nil {
                NoteControllers.retire(in: selection)
            }
            selection = moved.url
            return
        }
        // Clear the selection only when the item is truly gone from disk —
        // a transient scan miss during heavy file churn (e.g. the recording
        // pipeline writing into the note folder) must not tear down the
        // selected note view mid-recording.
        if let selection, FileTreeNode.find(selection, in: nodes) == nil,
            !FileManager.default.fileExists(atPath: selection.path)
        {
            self.selection = nil
        }
    }

    private static func fileIdentifier(at url: URL) -> Data? {
        (try? url.resourceValues(forKeys: [.fileResourceIdentifierKey]))?
            .fileResourceIdentifier as? Data
    }

    /// The folder new items land in: the selected organizational folder, the
    /// parent of a selected leaf, or the home root.
    public var targetFolderForNewItems: URL {
        guard let node = selectedNode else { return home.rootURL }
        switch node.kind {
        case .folder:
            return node.url
        case .note, .file:
            return node.url.deletingLastPathComponent()
        }
    }

    /// "New Note" with a name prompt: the dialog opens with
    /// the default name prefilled and selected, so typing replaces it;
    /// Return creates, Esc cancels.
    public func promptForNewNote(in folder: URL? = nil) {
        let parent = folder ?? targetFolderForNewItems
        let suggested = NoteOperations.availableNoteName(in: parent)
        guard let entered = NoteNamePrompt.run(suggestedName: suggested) else { return }
        // An emptied field falls back to the default name rather than failing.
        let name = NoteOperations.availableName(
            NoteOperations.fileName(from: entered) ?? suggested, in: parent)
        do {
            let url = try NoteOperations.createNote(named: name, in: parent)
            refresh()
            selection = url
        } catch {
            report(error, "Couldn't create \u{201C}\(name)\u{201D}")
        }
    }

    public func createFolder(in folder: URL? = nil) {
        let parent = folder ?? targetFolderForNewItems
        let name = NoteOperations.availableName("New Folder", in: parent)
        do {
            _ = try NoteOperations.createFolder(named: name, in: parent)
            refresh()
        } catch {
            report(error, "Couldn't create \u{201C}\(name)\u{201D}")
        }
    }

    public func rename(_ url: URL, to entered: String) {
        let oldName = url.lastPathComponent
        guard let newName = NoteOperations.fileName(from: entered), newName != oldName,
            let renamed = relocate(
                url, orReport: "Couldn't rename \u{201C}\(oldName)\u{201D}",
                { try NoteOperations.rename(url, to: newName) })
        else { return }
        SidebarOrder.renamed(from: oldName, to: newName, in: url.deletingLastPathComponent())
        // Retarget before refresh(): the folder is already moved, so
        // refresh() would see the stale selection pointing at a path
        // that no longer exists and clear it — closing the open note
        // on every rename of the selected note.
        retargetSelection(from: url, to: renamed)
        refresh()
    }

    /// Moves `url` with `action`, unless something is working in it. Its
    /// notes' controllers let go of the old path only once that worked: after
    /// a refused rename the open note goes on as before. Returns nil, with
    /// the reason in `failure`, when nothing was moved.
    private func relocate<Result>(
        _ url: URL, orReport title: String, _ action: () throws -> Result
    ) -> Result? {
        if let reason = NoteControllers.busyReason(in: url) {
            failure = Failure(title: title, message: reason)
            return nil
        }
        NotificationCenter.default.post(name: .simbiWillMoveNotes, object: nil)
        do {
            let result = try action()
            NoteControllers.retire(in: url)
            return result
        } catch {
            report(error, title)
            return nil
        }
    }

    private func report(_ error: any Error, _ title: String) {
        Log.files.error("\(title): \(error)")
        let message =
            if case NoteOperationError.alreadyExists = error {
                "There is already an item with that name."
            } else {
                error.localizedDescription
            }
        failure = Failure(title: title, message: message)
    }

    public func trash(_ url: URL) {
        let name = url.lastPathComponent
        guard
            relocate(
                url, orReport: "Couldn't move \u{201C}\(name)\u{201D} to the Trash",
                { try NoteOperations.trash(url) }) != nil
        else { return }
        SidebarOrder.removed(name, in: url.deletingLastPathComponent())
        refresh()
    }

    /// Moves `sources` into `folder` (the home root included), inserting at
    /// `childIndex` within the folder's displayed children (nil = append).
    /// Same-parent drops just reorder; cross-folder drops move on disk.
    /// Both persist the folder's order via `SidebarOrder`.
    public func move(_ sources: [URL], into folder: URL, at childIndex: Int?) {
        let folderPath = folder.standardizedFileURL.path
        let children =
            folderPath == home.rootURL.standardizedFileURL.path
            ? nodes
            : FileTreeNode.find(folder, in: nodes)?.children ?? []
        var names = children.map(\.name)
        var insertAt = childIndex.map { min(max($0, 0), names.count) } ?? names.count

        var movedNames: [String] = []
        for source in sources {
            let sourcePath = source.standardizedFileURL.path
            // Never drop a folder onto itself or into its own subtree.
            guard sourcePath != folderPath,
                !folderPath.hasPrefix(sourcePath + "/")
            else { continue }
            let sourceParent = source.deletingLastPathComponent()
            if sourceParent.standardizedFileURL.path == folderPath {
                if let old = names.firstIndex(of: source.lastPathComponent) {
                    names.remove(at: old)
                    if old < insertAt { insertAt -= 1 }
                }
                movedNames.append(source.lastPathComponent)
            } else {
                let name = NoteOperations.availableName(source.lastPathComponent, in: folder)
                let destination = folder.appending(path: name)
                guard
                    relocate(
                        source,
                        orReport: "Couldn't move \u{201C}\(source.lastPathComponent)\u{201D}",
                        { try FileManager.default.moveItem(at: source, to: destination) }) != nil
                else { continue }
                SidebarOrder.removed(source.lastPathComponent, in: sourceParent)
                movedNames.append(name)
                retargetSelection(from: source, to: destination)
            }
        }
        guard !movedNames.isEmpty else { return }
        names.insert(contentsOf: movedNames, at: insertAt)
        SidebarOrder.write(names, in: folder)
        refresh()
    }

    /// Keeps the selection pointing at a moved item — including one nested
    /// inside a moved folder.
    private func retargetSelection(from source: URL, to destination: URL) {
        guard let selection else { return }
        let selectedPath = selection.standardizedFileURL.path
        let sourcePath = source.standardizedFileURL.path
        if selectedPath == sourcePath {
            self.selection = destination
        } else if selectedPath.hasPrefix(sourcePath + "/") {
            let suffix = String(selectedPath.dropFirst(sourcePath.count + 1))
            self.selection = destination.appending(path: suffix)
        }
    }
}

/// Native name prompt for New Note. NSAlert (not SwiftUI `.alert`) because
/// a SwiftUI alert TextField caches its text from the first presentation
/// and later prompts open empty; NSAlert also guarantees the AppKit
/// behaviors the dialog relies on — initial first responder selects the
/// whole prefill, Return fires the default button, Esc cancels.
@MainActor
enum NoteNamePrompt {
    /// Returns the entered name, or nil on cancel.
    static func run(suggestedName: String) -> String? {
        let alert = NSAlert()
        alert.messageText = "New Note"
        alert.addButton(withTitle: "Create")
        alert.addButton(withTitle: "Cancel")
        let field = NSTextField(string: suggestedName)
        field.frame = NSRect(x: 0, y: 0, width: 230, height: 24)
        alert.accessoryView = field
        alert.window.initialFirstResponder = field
        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        return field.stringValue
    }
}
