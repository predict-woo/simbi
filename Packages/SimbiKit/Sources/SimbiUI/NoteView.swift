import SwiftUI

/// The detail column for a selected note: title, the editor pane and the
/// transcript pane. It stays up from one note to the next, because building
/// the split, the toolbar title and the bars anew is slow: a clicked note's
/// skeleton covers the panes until its own session takes over.
struct NoteView: View {
    let noteFolderURL: URL
    /// The latest open session: the previous note's while this one loads,
    /// nil before the first.
    let session: NoteSession?

    @State private var renameDialogShown = false
    @State private var renameText = ""

    private var isLoading: Bool { session?.noteFolderURL != noteFolderURL }

    var body: some View {
        NoteSplit(
            editor: {
                pane(skeleton: EditorSkeleton()) { NoteEditorPane(session: $0) }
            },
            transcript: {
                pane(skeleton: TranscriptPaneSkeleton()) { NoteTranscriptPane(session: $0) }
                    .background(.background.secondary)
            }
        )
        .navigationTitle(noteFolderURL.lastPathComponent)
        // Clicking the toolbar title opens the same rename dialog as the
        // sidebar's context menu. SwiftUI's binding navigationTitle is
        // documented to make the title editable but does nothing on macOS,
        // and replacing the title item wrecks the toolbar's flexible
        // layout — so an AppKit click hook on the title view it is.
        .background(
            ToolbarTitleClickCatcher {
                renameText = noteFolderURL.lastPathComponent
                renameDialogShown = true
            }
        )
        .renameAlert(isPresented: $renameDialogShown, name: $renameText) { name in
            guard !isLoading else { return }
            session?.renameNote(name)
        }
        .accessibilityElement(children: isLoading ? .ignore : .contain)
        .accessibilityLabel(isLoading ? "Loading \(noteFolderURL.lastPathComponent)" : "")
    }

    /// The outgoing note's content is only covered: taking it down is part
    /// of building the next note, not of the click. Disabled, so its editor
    /// takes no more typing.
    private func pane(
        skeleton: some View, @ViewBuilder content: (NoteSession) -> some View
    ) -> some View {
        ZStack {
            if let session {
                content(session)
                    .disabled(isLoading)
                    .opacity(isLoading ? 0 : 1)
                    .allowsHitTesting(!isLoading)
            }
            if isLoading {
                skeleton
            }
        }
    }
}
