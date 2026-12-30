import Foundation
import SimbiKit
import Testing

@testable import SimbiUI

@Suite("FileTreeModel live filesystem")
struct FileTreeModelTests {
    @Test("an externally moved parent keeps the selected note open")
    @MainActor
    func followsExternalMove() throws {
        let root = FileManager.default.temporaryDirectory
            .appending(path: "simbi-tree-model-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let group = root.appending(path: "Group")
        try FileManager.default.createDirectory(at: group, withIntermediateDirectories: true)
        let note = try NoteOperations.createNote(named: "Meeting", in: group)
        let model = FileTreeModel(home: SimbiHome(rootURL: root))
        model.refresh()
        model.selection = note

        let movedGroup = root.appending(path: "Renamed Group")
        try FileManager.default.moveItem(at: group, to: movedGroup)
        model.refresh()

        #expect(model.selection?.path == movedGroup.appending(path: "Meeting").path)
        #expect(model.selectedNode?.name == "Meeting")
    }

    @Test("a sidebar key press marks the selection as keyboard-driven")
    @MainActor
    func sidebarKeyboardSelectionIsFlagged() {
        let model = FileTreeModel(home: SimbiHome(rootURL: URL(filePath: "/tmp/simbi-origin")))
        let note = URL(filePath: "/tmp/simbi-origin/A", directoryHint: .isDirectory)

        model.selectFromSidebar(note, viaKeyboard: true)

        #expect(model.selection == note)
        #expect(model.selectionViaKeyboard)
    }

    @Test("a selection set in code right after a key press is not keyboard-driven")
    @MainActor
    func programmaticSelectionClearsKeyboardOrigin() {
        let model = FileTreeModel(home: SimbiHome(rootURL: URL(filePath: "/tmp/simbi-origin")))
        model.selectFromSidebar(
            URL(filePath: "/tmp/simbi-origin/A", directoryHint: .isDirectory), viaKeyboard: true)

        // E.g. New Note confirmed with Return: the model selects the new
        // note itself, not the sidebar.
        model.selection = URL(filePath: "/tmp/simbi-origin/New Note", directoryHint: .isDirectory)

        #expect(!model.selectionViaKeyboard)
    }

    /// A home with one folder of one note, the model showing it.
    @MainActor
    private func makeHome() throws -> (root: URL, note: URL, model: FileTreeModel) {
        let root = FileManager.default.temporaryDirectory
            .appending(path: "simbi-tree-model-\(UUID().uuidString)")
        let group = root.appending(path: "Group")
        try FileManager.default.createDirectory(at: group, withIntermediateDirectories: true)
        let note = try NoteOperations.createNote(named: "Meeting", in: group)
        let model = FileTreeModel(home: SimbiHome(rootURL: root))
        model.refresh()
        return (root, note, model)
    }

    @Test("a note Codex is writing into can't be renamed, moved or trashed, and the user is told")
    @MainActor
    func busyNoteStaysPut() throws {
        let (root, note, model) = try makeHome()
        defer { try? FileManager.default.removeItem(at: root) }
        SummaryController.shared(noteFolderURL: note).markWorkingForTesting()
        defer { NoteControllers.retire(in: root) }

        model.rename(note, to: "Renamed")
        #expect(model.failure != nil)
        model.failure = nil
        // Also not by way of the folder it is in.
        model.rename(note.deletingLastPathComponent(), to: "Renamed")
        #expect(model.failure != nil)
        model.failure = nil
        model.trash(note)
        #expect(model.failure != nil)
        #expect(FileManager.default.fileExists(atPath: note.path))
    }

    @Test("renaming a note ends its controllers, so nothing writes to the old path")
    @MainActor
    func renameRetiresControllers() async throws {
        let (root, note, model) = try makeHome()
        defer { try? FileManager.default.removeItem(at: root) }
        let recorder = RecordingController.shared(noteFolderURL: note)
        _ = TitleController.shared(noteFolderURL: note)
        _ = FilesModel.shared(noteFolderURL: note)

        model.rename(note, to: "Renamed")

        #expect(model.failure == nil)
        #expect(RecordingController.registry[note] == nil)
        #expect(TitleController.registry[note] == nil)
        #expect(FilesModel.registry[note] == nil)
        #expect(!FileManager.default.fileExists(atPath: note.path))
        // Whoever still holds the old one can't bring the folder back.
        recorder.resumePendingTranscription()
        try await Task.sleep(for: .milliseconds(100))
        #expect(!FileManager.default.fileExists(atPath: note.path))
    }

    @Test("a failed rename is shown, not swallowed")
    @MainActor
    func failedRenameIsReported() throws {
        let (root, note, model) = try makeHome()
        defer { try? FileManager.default.removeItem(at: root) }
        _ = try NoteOperations.createNote(named: "Taken", in: note.deletingLastPathComponent())
        model.rename(note, to: "Taken")
        #expect(model.failure?.message == "There is already an item with that name.")
    }

    @Test("after a refused rename the open note's controllers carry on")
    @MainActor
    func refusedRenameKeepsControllers() throws {
        let (root, note, model) = try makeHome()
        defer { try? FileManager.default.removeItem(at: root) }
        defer { NoteControllers.retire(in: root) }
        _ = try NoteOperations.createNote(named: "Taken", in: note.deletingLastPathComponent())
        let files = FilesModel.shared(noteFolderURL: note)
        model.rename(note, to: "Taken")
        #expect(FilesModel.registry[note] === files)
    }

    @Test("confirming the rename dialog without a change does nothing")
    @MainActor
    func unchangedNameIsFine() throws {
        let (root, note, model) = try makeHome()
        defer { try? FileManager.default.removeItem(at: root) }
        model.rename(note, to: "Meeting")
        #expect(model.failure == nil)
        #expect(FileManager.default.fileExists(atPath: note.path))
    }

    @Test("text typed right before a rename moves along with the note")
    @MainActor
    func renameKeepsUnsavedText() throws {
        let (root, note, model) = try makeHome()
        defer { try? FileManager.default.removeItem(at: root) }
        let document = AutosavingDocument(fileURL: note.appending(path: "note.md"))
        document.text = "typed just now"
        model.rename(note, to: "Renamed")
        let moved = note.deletingLastPathComponent().appending(path: "Renamed/note.md")
        #expect(try String(contentsOf: moved, encoding: .utf8) == "typed just now")
    }

    @Test("a notes folder that can't be created is reported, and can be tried again")
    @MainActor
    func missingRootIsReported() throws {
        let parent = FileManager.default.temporaryDirectory
            .appending(path: "simbi-tree-model-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: parent) }
        // A file where the folder's parent should be, like a drive that isn't there.
        try Data().write(to: parent)
        let model = FileTreeModel(home: SimbiHome(rootURL: parent.appending(path: "Simbi")))
        model.start()
        #expect(model.bootstrapError != nil)

        try FileManager.default.removeItem(at: parent)
        model.start()
        #expect(model.bootstrapError == nil)
    }
}
