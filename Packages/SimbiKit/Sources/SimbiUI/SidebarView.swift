import AppKit
@preconcurrency import OutlineViewKit
import SimbiKit
import SwiftUI

/// The file tree over `~/Simbi`. Notes are leaves with a distinct icon;
/// context menu offers the plain FS operations (SPEC.md §6).
///
/// Rendered with the vendored OutlineViewKit (`NSOutlineView`) rather than
/// SwiftUI `List`/`OutlineGroup`, which on macOS supports neither dragging
/// rows between folders nor manual reordering. Order edits persist via
/// `SidebarOrder`.
struct SidebarView: View {
    @Bindable var model: FileTreeModel

    @State private var renameTarget: FileTreeNode?
    @State private var renameText = ""

    var body: some View {
        OutlineView(
            model.nodes,
            children: \.children,
            selection: selectedNode
        ) { node in
            SidebarCellView(node: node)
        }
        .outlineViewStyle(.sourceList)
        .quietRowSelection()
        // Folders are containers, not documents: clicking one toggles its
        // expansion, and the selection only ever points at notes and files.
        .selectableRows { $0.kind != .folder }
        .hoverHighlight(color: NSColor(Color.hoverFill), cornerRadius: Design.Radius.row)
        .dragDataSource { node in
            let item = NSPasteboardItem()
            item.setString(node.url.standardizedFileURL.path, forType: .simbiSidebarItem)
            return item
        }
        .onDrop(of: [.simbiSidebarItem], receiver: SidebarDropReceiver(model: model))
        .contextMenu { node in
            contextMenu(for: node)
        }
        // Finder-style: Return on the focused, selected row opens Rename.
        // Focus leaves the outline on any click elsewhere, so Return while
        // typing in the note or after clicking Record never lands here.
        // Always reports handled, so a refused Return is silent.
        .onReturnKey { node in
            let capturing = RecordingController.isCapturing(noteFolderURL: node.url)
            if Self.allowsReturnRename(node, isCapturing: capturing) {
                renameText = node.name
                renameTarget = node
            }
            return true
        }
        .resignsFocusOnOutsideClick()
        .renameAlert(isPresented: renameAlertPresented, name: $renameText) { name in
            if let target = renameTarget {
                model.rename(target.url, to: name)
            }
            renameTarget = nil
        }
    }

    /// Whether Return may open Rename for `node`. Folders aren't selectable
    /// (they toggle on click), and a recording note refuses: renaming moves
    /// its folder out from under the live recorder.
    nonisolated static func allowsReturnRename(_ node: FileTreeNode, isCapturing: Bool) -> Bool {
        node.kind != .folder && !isCapturing
    }

    private var selectedNode: Binding<FileTreeNode?> {
        Binding(
            get: { model.selectedNode },
            // Runs inside the outline view's key or mouse handling, so the
            // current event says whether a key press moved the selection.
            set: {
                model.selectFromSidebar(
                    $0?.url, viaKeyboard: NoteOpenCoordinator.isKeyboardDriven(NSApp.currentEvent))
            }
        )
    }

    private var renameAlertPresented: Binding<Bool> {
        Binding(
            get: { renameTarget != nil },
            set: { presented in
                if !presented { renameTarget = nil }
            }
        )
    }

    /// Per-row context menu; `nil` node means the empty area below the rows,
    /// which acts on the home root.
    private func contextMenu(for node: FileTreeNode?) -> NSMenu {
        let menu = NSMenu()
        guard let node else {
            menu.addItem(
                HandlerMenuItem("New Note") { model.promptForNewNote(in: model.home.rootURL) })
            menu.addItem(
                HandlerMenuItem("New Folder") { model.createFolder(in: model.home.rootURL) })
            return menu
        }
        if node.kind == .folder {
            menu.addItem(
                HandlerMenuItem("New Note") {
                    model.promptForNewNote(in: node.url)
                })
            menu.addItem(
                HandlerMenuItem("New Folder") {
                    model.createFolder(in: node.url)
                })
            menu.addItem(.separator())
        }
        menu.addItem(
            HandlerMenuItem("Rename…") {
                renameText = node.name
                renameTarget = node
            })
        menu.addItem(
            HandlerMenuItem("Reveal in Finder") {
                NSWorkspace.shared.activateFileViewerSelecting([node.url])
            })
        menu.addItem(.separator())
        menu.addItem(HandlerMenuItem("Move to Trash") { model.trash(node.url) })
        return menu
    }
}
