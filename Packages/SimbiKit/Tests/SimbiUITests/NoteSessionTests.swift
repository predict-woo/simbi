import AppKit
import SimbiKit
import SwiftUI
import Testing

@testable import SimbiUI

/// Two real notes in a window, switched the way the sidebar switches them.
@MainActor
@Suite("Note session", .serialized)
struct NoteSessionTests {
    @MainActor
    private final class Fixture {
        let root: URL
        let model: FileTreeModel
        let opener = NoteOpenCoordinator()
        let window: NSWindow

        init(notes: [String: String]) throws {
            root = FileManager.default.temporaryDirectory
                .appending(path: "simbi-session-\(UUID().uuidString)", directoryHint: .isDirectory)
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
            for (name, text) in notes {
                let note = try NoteOperations.createNote(named: name, in: root)
                try text.write(
                    to: note.appending(path: "note.md"), atomically: true, encoding: .utf8)
            }
            model = FileTreeModel(home: SimbiHome(rootURL: root))
            model.refresh()
            window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 900, height: 600),
                styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = NSHostingView(
                rootView: NoteDetailPane(opener: opener, model: model)
                    .frame(width: 900, height: 600))
            window.orderFront(nil)
        }

        var editor: NSTextView? {
            window.contentView?.firstDescendant { ($0 as? NSTextView)?.isEditable == true }
                as? NSTextView
        }

        func url(_ name: String) -> URL { model.nodes.first { $0.name == name }!.url }

        func text(_ name: String) throws -> String {
            try String(contentsOf: url(name).appending(path: "note.md"), encoding: .utf8)
        }

        func open(_ name: String, showing text: String) async throws {
            model.selection = url(name)
            try await eventually { self.editor?.string == text }
        }

        func tearDown() {
            window.close()
            try? FileManager.default.removeItem(at: root)
        }
    }

    private func type(_ text: String, into editor: NSTextView) {
        editor.window?.makeFirstResponder(editor)
        editor.insertText(text, replacementRange: NSRange(location: 0, length: 0))
    }

    @Test("typing lands in the note on screen, also right before switching away")
    func typingStaysInItsNote() async throws {
        let fixture = try Fixture(notes: ["Alpha": "alpha", "Beta": "beta"])
        defer { fixture.tearDown() }

        try await fixture.open("Alpha", showing: "alpha")
        type("1 ", into: try #require(fixture.editor))
        try await fixture.open("Beta", showing: "beta")
        try await eventually { try fixture.text("Alpha") == "1 alpha" }

        type("2 ", into: try #require(fixture.editor))
        try await fixture.open("Alpha", showing: "1 alpha")
        try await eventually { try fixture.text("Beta") == "2 beta" }
        #expect(try fixture.text("Alpha") == "1 alpha")
    }

    @Test("the previous note's editor takes no typing while the next note loads")
    func coveredEditorIsReadOnly() async throws {
        let fixture = try Fixture(notes: ["Alpha": "alpha", "Beta": "beta"])
        defer { fixture.tearDown() }
        try await fixture.open("Alpha", showing: "alpha")
        let editor = try #require(fixture.editor)
        fixture.model.selection = fixture.url("Beta")
        try await eventually { !editor.isEditable }
    }

    @Test("coming back to the note that is still up shows it without loading it again")
    func returningKeepsTheSession() async throws {
        let fixture = try Fixture(notes: ["Alpha": "alpha", "Beta": "beta"])
        defer { fixture.tearDown() }
        try await fixture.open("Alpha", showing: "alpha")
        let editor = try #require(fixture.editor)
        fixture.model.selection = fixture.url("Beta")
        try await eventually { !editor.isEditable }
        fixture.model.selection = fixture.url("Alpha")
        try await eventually { editor.isEditable }
        #expect(fixture.editor === editor)
    }

    @Test("code blocks follow a switch between light and dark mode")
    func codeBlocksFollowAppearance() async throws {
        let code = "text\n\n```swift\nlet a = 1\n```\n"
        let before = NSApp.appearance
        defer { NSApp.appearance = before }
        NSApp.appearance = NSAppearance(named: .aqua)
        let fixture = try Fixture(notes: ["Alpha": code])
        defer { fixture.tearDown() }
        try await fixture.open("Alpha", showing: code)

        func codeColors() -> Set<NSColor> {
            guard let storage = fixture.editor?.textStorage else { return [] }
            var colors: Set<NSColor> = []
            let block = (storage.string as NSString).range(of: "let a = 1")
            storage.enumerateAttribute(.foregroundColor, in: block) { value, _, _ in
                if let color = value as? NSColor { colors.insert(color) }
            }
            return colors
        }
        let light = codeColors()
        #expect(!light.isEmpty)
        NSApp.appearance = NSAppearance(named: .darkAqua)
        try await eventually { !codeColors().isEmpty && codeColors() != light }
    }
}
