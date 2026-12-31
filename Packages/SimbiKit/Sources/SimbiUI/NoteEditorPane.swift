import SimbiKit
import SwiftUI

/// The left pane: the tab strip, the `note.md` and AI notes editors and the
/// files section.
struct NoteEditorPane: View {
    @Bindable var session: NoteSession

    private var recorder: RecordingController { session.recorder }
    private var summary: SummaryController { session.summary }

    /// The strip exists once AI notes exist, are being generated,
    /// or the last attempt failed; never before.
    private var tabStripVisible: Bool {
        Flags.uiPreview || summary.summaryExists || summary.status != .idle
    }

    var body: some View {
        VStack(spacing: 0) {
            if tabStripVisible {
                // No hairline below: the strip reads as part of the document,
                // not separate chrome (user call, 2026-08-10). Regenerate
                // belongs to the AI Notes tab only.
                EditorTabStrip(
                    selected: $session.selectedTab,
                    showRegenerate: !recorder.status.isCapturing && session.selectedTab == .aiNotes,
                    regenerateEnabled: summary.codexAvailable,
                    isWorking: summary.status == .working,
                    regenerateHelp: regenerateHelp,
                    onRegenerate: { summary.regenerate() })
            } else if summary.canOfferFirstGeneration && !recorder.status.isCapturing {
                // Issue #3: a note with a transcript but no AI notes has no
                // strip, so no generation entry point. Offer one in the exact
                // spot the regenerate button occupies once the strip exists;
                // pressing it flips status to .working, which swaps this row
                // for the real strip mid-generation.
                generateOfferRow
            }
            if tabStripVisible && session.selectedTab == .aiNotes {
                aiNotesPane
            } else {
                VStack(spacing: 0) {
                    DocumentBanner(document: session.document)
                    editor(of: session.document)
                }
            }
            Divider()
            FilesSection(model: session.files)
                .id(session.noteFolderURL)
        }
        // A generation starting pulls the AI Notes tab forward.
        .onChange(of: summary.status) { _, status in
            if status == .working {
                session.selectedTab = .aiNotes
            }
        }
        .onChange(of: summary.generationCount) {
            // The summarizer thread just rewrote summary.md on disk;
            // force an immediate refresh in addition to the live document's
            // coalesced watcher. Safe: the editor is hit-disabled while working.
            session.aiDocument.refreshFromDisk()
        }
    }

    /// An editor belongs to one file for life: the engine keeps the binding
    /// it was created with, so a reused one would save into the wrong note.
    private func editor(
        of document: AutosavingDocument, preview: String? = nil
    ) -> some View {
        MarkdownEditor(
            text: preview.map(Binding.constant) ?? Bindable(document).text,
            documentId: document.fileURL.path, onLinkClick: session.followLink
        )
        .id(document.fileURL)
    }

    /// A strip-shaped row holding only the generate button. The hidden tab
    /// label is a height ghost: it gives this row the strip's exact height
    /// so the working-state handoff to the real strip doesn't shift the
    /// editor.
    private var generateOfferRow: some View {
        HStack(spacing: Design.paneInset) {
            Text("AI Notes")
                .font(.body.weight(.semibold))
                .padding(.vertical, Design.innerGap)
                .hidden()
            Spacer()
            Button(action: { summary.generate() }) {
                Image(systemName: "sparkles")
                    .font(.meta)
                    .foregroundStyle(.secondary)
            }
            .buttonStyle(HoverCircleButtonStyle(inset: Design.iconGap))
            .disabled(!summary.codexAvailable)
            .help(
                summary.codexAvailable
                    ? "Generate AI notes from the recording"
                    : "AI notes need the ChatGPT app. See the sidebar footer.")
        }
        .padding(.horizontal, Design.paneInset)
        .padding(.vertical, Design.stripPadding)
    }

    private var regenerateHelp: String {
        if summary.status == .working { return "Updating AI notes" }
        if !summary.codexAvailable {
            return "AI notes need the ChatGPT app. See the sidebar footer."
        }
        return "Update AI notes from the latest recording"
    }

    /// The AI Notes tab's states: a failed banner with retry, the
    /// first-generation placeholder, or the summary editor — read-only
    /// while an update is in flight (`allowsHitTesting(false)` is the whole
    /// read-only mechanism: the completion write may replace the text, so
    /// typing must be off).
    @ViewBuilder private var aiNotesPane: some View {
        if case .failed = summary.status {
            // Try Again disappears while a recording runs (no
            // trigger while recording); the banner itself stays so the
            // failure remains explained.
            StatusBanner(
                message: "AI notes couldn't be updated.",
                actionTitle: recorder.status.isCapturing ? nil : "Try Again",
                action: recorder.status.isCapturing ? nil : { summary.generate() }
            )
        }
        DocumentBanner(document: session.aiDocument)
        // Keyed to the run, not summary.md's existence: the thread writes
        // the file mid-turn, so a file-keyed placeholder dropped seconds
        // before generationCount reloaded the editor — an empty flash.
        if summary.firstGenerationInFlight || Flags.uiPreviewSummaryLoading {
            firstGenerationPlaceholder
        } else {
            editor(
                of: session.aiDocument,
                preview: Flags.uiPreview && !summary.summaryExists ? Self.previewSummary : nil
            )
            .allowsHitTesting(summary.status != .working)
            .opacity(summary.status == .working ? 0.6 : 1)
        }
    }

    private var firstGenerationPlaceholder: some View {
        VStack(spacing: Design.rowGap) {
            Spacer()
            ProgressView()
            VStack(spacing: Design.innerGap) {
                Text("Writing your AI notes.")
                    .foregroundStyle(.secondary)
                Text("Simbi is reading the transcript and your notes to build a clean summary.")
                    .foregroundStyle(.tertiary)
            }
            .font(.body)
            .multilineTextAlignment(.center)
            Spacer()
        }
        .frame(maxWidth: .infinity)
    }

    /// Sample AI notes for `SIMBI_UI_PREVIEW=1` when no summary.md exists.
    private static let previewSummary = """
        # Weekly sync

        ## Launch
        - Launch slips to Friday; QA needs the extra days [[12:34]]
        - Sam owns the rollback plan [[18:02]]

        ## Action items
        - Dana files the status update today
        """
}
