import Foundation
import SimbiKit
import Testing

@testable import SimbiUI

/// Return on a focused sidebar row opens Rename for notes and loose files,
/// but never for folders (they aren't selectable) or for a note that is
/// recording: renaming moves its folder out from under the live recorder.
@Suite("Sidebar Return rename")
struct SidebarReturnRenameTests {
    private func node(_ kind: FileTreeNode.Kind) -> FileTreeNode {
        FileTreeNode(
            url: URL(filePath: "/tmp/simbi-sidebar-return/Item", directoryHint: .isDirectory),
            name: "Item", kind: kind, children: kind == .folder ? [] : nil)
    }

    @Test("an idle note allows Return rename")
    func idleNoteAllowsReturnRename() {
        #expect(SidebarView.allowsReturnRename(node(.note), isCapturing: false))
    }

    @Test("a recording note refuses Return rename")
    func recordingNoteRefusesReturnRename() {
        #expect(!SidebarView.allowsReturnRename(node(.note), isCapturing: true))
    }

    @Test("a loose file allows Return rename")
    func looseFileAllowsReturnRename() {
        #expect(SidebarView.allowsReturnRename(node(.file), isCapturing: false))
    }

    @Test("a folder never Return-renames")
    func folderNeverReturnRenames() {
        #expect(!SidebarView.allowsReturnRename(node(.folder), isCapturing: false))
    }
}
