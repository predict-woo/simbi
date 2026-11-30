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
}
