import AppKit
import Testing

@testable import OutlineViewKit

/// The outline's highlight must always reflect the element SwiftUI binds
/// as selected (see VENDORED.md): revealed inside collapsed folders,
/// scrolled into view, retried until its row exists, restored after an
/// empty-area click — without echoing programmatic changes back as user
/// selections.
@MainActor
@Suite("Outline selection sync")
struct OutlineViewSelectionTests {
    struct Node: Identifiable, Equatable {
        let id: String
        var children: [Node]?
    }

    private typealias Controller = OutlineViewController<[Node], NoDropReceiver<Node>>

    /// Every id the outline reports through `selectionChanged`.
    private final class Recorder {
        var ids: [String?] = []
    }

    private static func leaf(_ id: String) -> Node { Node(id: id, children: nil) }

    private let a = Self.leaf("a")
    private let r = Self.leaf("r")
    private var folder: Node { Node(id: "f", children: [a]) }

    private func make(
        _ nodes: [Node], height: CGFloat = 100, recorder: Recorder = Recorder()
    ) -> Controller {
        let controller = Controller(
            data: nodes,
            childrenSource: .keyPath(\.children),
            content: { NSTextField(labelWithString: $0.id) },
            selectionChanged: { recorder.ids.append($0?.id) },
            separatorInsets: nil)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: height),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        // The window adopts the controller view's size, so size it first;
        // otherwise the scroll view is 0×0 and visibleRect is empty.
        controller.view.frame = NSRect(x: 0, y: 0, width: 300, height: height)
        window.contentViewController = controller
        window.orderFront(nil)
        window.contentView?.layoutSubtreeIfNeeded()
        controller.updateData(newValue: nodes)
        return controller
    }

    private func selectedID(_ controller: Controller) -> String? {
        let row = controller.outlineView.selectedRow
        guard row >= 0 else { return nil }
        return (controller.outlineView.item(atRow: row) as? OutlineViewItem<[Node]>)?.id
    }

    @Test("a new selection inside a collapsed folder expands the folder")
    func newSelectionInsideCollapsedFolderExpandsIt() {
        let controller = make([folder, r])
        controller.changeSelectedItem(to: r)
        controller.changeSelectedItem(to: a)

        #expect(controller.outlineView.isItemExpanded(controller.outlineView.item(atRow: 0)))
        #expect(selectedID(controller) == "a")
    }

    @Test("a folder the user collapsed stays collapsed through refreshes")
    func userCollapsedFolderStaysCollapsedOnRefresh() {
        let nodes = [folder, r]
        let controller = make(nodes)
        controller.changeSelectedItem(to: a)
        controller.outlineView.collapseItem(controller.outlineView.item(atRow: 0))

        for _ in 0..<3 {
            controller.updateData(newValue: nodes)
            controller.changeSelectedItem(to: a)
        }

        #expect(!controller.outlineView.isItemExpanded(controller.outlineView.item(atRow: 0)))
        #expect(controller.outlineView.selectedRow == -1)
    }

    @Test("a momentary nil selection doesn't re-expand a folder the user collapsed")
    func transientNilSelectionKeepsUserCollapse() {
        let nodes = [folder, r]
        let controller = make(nodes)
        controller.changeSelectedItem(to: a)
        controller.outlineView.collapseItem(controller.outlineView.item(atRow: 0))

        // A refresh whose scan briefly misses the open note binds nil.
        controller.changeSelectedItem(to: nil)
        controller.updateData(newValue: nodes)
        controller.changeSelectedItem(to: a)

        #expect(!controller.outlineView.isItemExpanded(controller.outlineView.item(atRow: 0)))
    }

    @Test("a repeat of the bound selection never overrides a row the user is clicking")
    func repeatSelectionLeavesInProgressClickAlone() {
        let controller = make([a, r])
        controller.changeSelectedItem(to: r)

        // Mouse-down highlights the clicked row; the change is reported
        // only on mouse-up. A refresh landing in between repeats `r`.
        controller.delegate.isApplyingSelection = true
        controller.outlineView.selectRowIndexes([0], byExtendingSelection: false)
        controller.delegate.isApplyingSelection = false
        controller.changeSelectedItem(to: r)

        #expect(selectedID(controller) == "a")
    }

    @Test("a selection whose row doesn't exist yet is applied once it appears")
    func selectionMissingFromDataAppliesOnceItAppears() {
        let b = Self.leaf("b")
        let controller = make([r])
        controller.changeSelectedItem(to: b)
        #expect(controller.outlineView.selectedRow == -1)

        controller.updateData(newValue: [b, r])
        controller.changeSelectedItem(to: b)

        #expect(selectedID(controller) == "b")
    }

    @Test("programmatic selection is not echoed back as a user selection")
    func programmaticSelectionIsNotEchoedBack() {
        let recorder = Recorder()
        let controller = make([folder, r], recorder: recorder)
        controller.changeSelectedItem(to: r)
        controller.changeSelectedItem(to: a)

        #expect(recorder.ids.isEmpty)
    }

    @Test("a new selection is scrolled into view")
    func newSelectionScrollsIntoView() {
        let nodes = (0..<40).map { Self.leaf("n\($0)") }
        let controller = make(nodes)
        controller.changeSelectedItem(to: nodes[39])

        #expect(selectedID(controller) == "n39")
        #expect(controller.outlineView.visibleRect.intersects(controller.outlineView.rect(ofRow: 39)))
    }

    @Test("an empty-area click doesn't clear the highlight")
    func clearedHighlightIsRestored() {
        let recorder = Recorder()
        let controller = make([r], recorder: recorder)
        controller.changeSelectedItem(to: r)

        controller.outlineView.deselectAll(nil)

        #expect(selectedID(controller) == "r")
        #expect(recorder.ids.isEmpty)
    }

    @Test("a user selection is still reported")
    func userSelectionIsStillReported() {
        let recorder = Recorder()
        let controller = make([Self.leaf("a2"), r], recorder: recorder)
        controller.changeSelectedItem(to: r)

        controller.outlineView.selectRowIndexes([0], byExtendingSelection: false)

        #expect(recorder.ids == ["a2"])
    }

    @Test("renaming the selected item keeps the highlight")
    func renamedSelectionKeepsHighlight() {
        let x = Self.leaf("x")
        let a2 = Self.leaf("a2")
        let controller = make([x, a, r])
        controller.changeSelectedItem(to: a)

        controller.updateData(newValue: [x, a2, r])
        controller.changeSelectedItem(to: a2)

        #expect(selectedID(controller) == "a2")
    }
}
