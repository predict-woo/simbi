import AppKit
import Testing

@testable import OutlineViewKit

/// Keyboard-focus behaviors added to `MenuOutlineView` (see VENDORED.md):
/// Return on the selected row runs an action, and a click outside the
/// outline releases its keyboard focus so Return no longer reaches it.
/// Unhandled keys are never driven through `keyDown` here: AppKit beeps.
@MainActor
@Suite("MenuOutlineView keyboard focus")
struct MenuOutlineViewKeyboardTests {
    struct Node: Identifiable, Equatable {
        let id: String
        var children: [Node]?
    }

    private typealias Controller = OutlineViewController<[Node], NoDropReceiver<Node>>

    /// A 600×400 window: the outline fills the left 300 pt, a text field
    /// sits in the right half.
    private struct Fixture {
        let window: NSWindow
        let controller: Controller
        let textField: NSTextField
        var outline: MenuOutlineView { controller.outlineView }
    }

    private func makeFixture() -> Fixture {
        let nodes = [Node(id: "a", children: nil), Node(id: "r", children: nil)]
        let controller = Controller(
            data: nodes,
            childrenSource: .keyPath(\.children),
            content: { NSTextField(labelWithString: $0.id) },
            selectionChanged: { _ in },
            separatorInsets: nil)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 600, height: 400),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let content = NSView(frame: NSRect(x: 0, y: 0, width: 600, height: 400))
        controller.view.frame = NSRect(x: 0, y: 0, width: 300, height: 400)
        content.addSubview(controller.view)
        let textField = NSTextField(frame: NSRect(x: 350, y: 180, width: 200, height: 24))
        content.addSubview(textField)
        window.contentView = content
        window.orderFront(nil)
        window.contentView?.layoutSubtreeIfNeeded()
        controller.updateData(newValue: nodes)
        return Fixture(window: window, controller: controller, textField: textField)
    }

    private func keyDown(_ keyCode: UInt16, characters: String, in window: NSWindow) -> NSEvent {
        NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: window.windowNumber, context: nil, characters: characters,
            charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode)!
    }

    private func id(of item: Any?) -> String? {
        (item as? OutlineViewItem<[Node]>)?.id
    }

    @Test("plain Return and keypad Enter qualify; modified Return and other keys don't")
    func plainReturnAndKeypadEnterQualify() {
        #expect(MenuOutlineView.isPlainReturn(keyCode: 36, modifierFlags: []))
        #expect(MenuOutlineView.isPlainReturn(keyCode: 76, modifierFlags: [.numericPad]))
        #expect(!MenuOutlineView.isPlainReturn(keyCode: 36, modifierFlags: [.command]))
        #expect(!MenuOutlineView.isPlainReturn(keyCode: 36, modifierFlags: [.shift]))
        #expect(!MenuOutlineView.isPlainReturn(keyCode: 36, modifierFlags: [.option]))
        #expect(!MenuOutlineView.isPlainReturn(keyCode: 36, modifierFlags: [.control]))
        #expect(!MenuOutlineView.isPlainReturn(keyCode: 49, modifierFlags: []))
    }

    @Test("Return targets the single selected row, or nothing")
    func returnItemIsTheSingleSelectedRow() {
        let fixture = makeFixture()
        #expect(fixture.outline.itemForReturnKey() == nil)

        fixture.outline.selectRowIndexes([1], byExtendingSelection: false)

        #expect(id(of: fixture.outline.itemForReturnKey()) == "r")
    }

    @Test("Return on the selected row calls the handler with its item")
    func returnOnSelectedRowCallsHandler() {
        let fixture = makeFixture()
        var received: [String?] = []
        fixture.outline.returnKeyHandler = { item in
            received.append(self.id(of: item))
            return true
        }
        fixture.outline.selectRowIndexes([0], byExtendingSelection: false)

        fixture.outline.keyDown(with: keyDown(36, characters: "\r", in: fixture.window))

        #expect(received == ["a"])
    }

    @Test("the OutlineView modifier hands the handler the element")
    func onReturnKeyModifierUnwrapsElement() {
        let fixture = makeFixture()
        var received: [String] = []
        fixture.controller.setReturnKeyAction { node in
            received.append(node.id)
            return true
        }
        fixture.outline.selectRowIndexes([1], byExtendingSelection: false)

        fixture.outline.keyDown(with: keyDown(76, characters: "\u{3}", in: fixture.window))

        #expect(received == ["r"])
    }

    @Test("a click outside the focused outline releases its focus")
    func outsideClickResignsFocus() {
        let fixture = makeFixture()
        fixture.window.makeFirstResponder(fixture.outline)

        fixture.outline.resignFocusIfOutside(clickInWindow: NSPoint(x: 450, y: 200))

        #expect(fixture.window.firstResponder !== fixture.outline)
    }

    @Test("a click inside the focused outline keeps its focus")
    func insideClickKeepsFocus() {
        let fixture = makeFixture()
        fixture.window.makeFirstResponder(fixture.outline)

        fixture.outline.resignFocusIfOutside(clickInWindow: NSPoint(x: 100, y: 200))

        #expect(fixture.window.firstResponder === fixture.outline)
    }

    @Test("an outside click leaves another focused view alone")
    func outsideClickLeavesOtherRespondersAlone() {
        let fixture = makeFixture()
        fixture.window.makeFirstResponder(fixture.textField)
        let before = fixture.window.firstResponder
        #expect(before !== fixture.outline)

        fixture.outline.resignFocusIfOutside(clickInWindow: NSPoint(x: 450, y: 200))

        #expect(fixture.window.firstResponder === before)
    }

    @Test("the mouse monitor passes the event through unchanged")
    func monitoredMouseDownPassesEventThrough() {
        let fixture = makeFixture()
        fixture.window.makeFirstResponder(fixture.outline)
        let event = NSEvent.mouseEvent(
            with: .leftMouseDown, location: NSPoint(x: 450, y: 200), modifierFlags: [],
            timestamp: 0, windowNumber: fixture.window.windowNumber, context: nil,
            eventNumber: 0, clickCount: 1, pressure: 1)!

        #expect(fixture.outline.handleMonitoredMouseDown(event) === event)
        #expect(fixture.window.firstResponder !== fixture.outline)
    }
}
