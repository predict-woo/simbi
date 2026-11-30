import SplitViewKit
import SwiftUI

/// The note's editor | transcript split, shared by `NoteView` and
/// `NoteSkeletonView` so the skeleton lands in exactly the real note's
/// geometry: same divider position, same pane floors, same hairline.
struct NoteSplit<Editor: View, Transcript: View>: View {
    @ViewBuilder let editor: () -> Editor
    @ViewBuilder let transcript: () -> Transcript

    /// Pane floors in points (converted to fractions for SplitViewKit) and
    /// the initial divider position, matching the old 560/380 ideal split.
    private static var editorMinWidth: CGFloat { 260 }
    private static var transcriptMinWidth: CGFloat { 220 }

    var body: some View {
        // Vendored SplitViewKit (pure SwiftUI), not HSplitView: the
        // macOS 26 NSSplitView bridge pins the window minimum at a bogus
        // constant, draws its divider through the glass titlebar, and
        // detaches from the trailing edge when the window shrinks after
        // a divider drag. See Sources/SplitViewKit/VENDORED.md. The
        // GeometryReader converts the pane floors (in points) to the
        // fractions SplitViewKit expects; the 481 floor keeps the
        // fractions sane before layout settles.
        GeometryReader { geo in
            let width = max(geo.size.width, 481)
            HSplit(left: editor, right: transcript)
                .fraction(NoteSplitFraction.shared)
                .constraints(
                    minPFraction: Self.editorMinWidth / width,
                    minSFraction: Self.transcriptMinWidth / width
                )
                .styling(color: .hairline, inset: 0, visibleThickness: 1, invisibleThickness: 9)
        }
        // The rule under the glass toolbar, tucked 1pt up so it coincides
        // with the titlebar scroll pocket's own bottom hairline. Content at
        // the top edge keeps that pocket alive; drawing our rule in the
        // same spot means exactly one 1pt line renders whether the pocket
        // is present (its line, ours behind the backdrop) or not (ours).
        .overlay(alignment: .top) {
            Hairline().offset(y: -1)
        }
        .frame(minWidth: 480)
    }
}

/// The divider position, shared by every note view (and its skeleton) for
/// the app session so the ratio survives note switches (spec
/// 2026-08-11-shared-split-ratio). One stable instance is also what
/// SplitViewKit needs: it resets its internal fraction whenever the
/// holder's value changes between renders, so a holder rebuilt per view
/// (the old @State) snapped the divider back to 0.6 on every note switch.
/// Session-only by design: never persisted.
@MainActor
enum NoteSplitFraction {
    static let shared = FractionHolder(0.6)
}

/// What a clicked note shows while it loads (fast-note-switching spec):
/// the real note's layout with redacted placeholder lines, titled with the
/// clicked note, so the previous note's content never lingers. Static on
/// purpose: an animation would stall while the real note builds.
struct NoteSkeletonView: View {
    let title: String

    var body: some View {
        NoteSplit(editor: { editorPane }, transcript: { transcriptPane })
            .navigationTitle(title)
            .toolbar {
                // The real note's toolbar items, inert while loading, so the
                // toolbar keeps its shape when the note lands.
                ToolbarItem {
                    Button {
                    } label: {
                        Label("Chat", systemImage: "bubble.left.and.bubble.right")
                    }
                    .disabled(true)
                }
                ToolbarItem {
                    Button("Show in Finder", systemImage: "folder") {}
                        .disabled(true)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Loading \(title)")
    }

    private static let editorLineLengths = [34, 52, 47, 58, 21, 44]

    private var editorPane: some View {
        VStack(alignment: .leading, spacing: Design.rowGap) {
            HStack(spacing: Design.rowGap) {
                Text("My Notes")
                Text("AI Notes")
            }
            .font(.metaSemibold)
            .padding(.vertical, Design.stripPadding)
            ForEach(Self.editorLineLengths.indices, id: \.self) { index in
                Text(String(repeating: "m", count: Self.editorLineLengths[index]))
                    .font(.system(size: Design.editorFontSize))
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, Design.editorInset)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .redacted(reason: .placeholder)
    }

    private var transcriptPane: some View {
        VStack(spacing: 0) {
            HStack(spacing: Design.rowGap) {
                Text("0:00")
                Text(String(repeating: "m", count: 24))
                Text("00:00")
            }
            .font(.metaMono)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, Design.paneInset)
            .padding(.vertical, Design.stripPadding)
            .redacted(reason: .placeholder)
            Divider()
            TranscriptSkeleton()
        }
        // The real transcript pane's surface, so the pane doesn't change
        // shade when the note lands.
        .background(.background.secondary)
    }
}

/// Placeholder cue rows: the transcript pane while its note is loading,
/// and the cue list's stand-in during a note's first build stage.
struct TranscriptSkeleton: View {
    private static let cueLineLengths = [48, 31, 55, 40, 26, 51]

    var body: some View {
        VStack(alignment: .leading, spacing: Design.rowGap) {
            ForEach(Self.cueLineLengths.indices, id: \.self) { index in
                VStack(alignment: .leading, spacing: Design.innerGap) {
                    Text("Speaker 0:00")
                        .font(.metaSemibold)
                    Text(String(repeating: "m", count: Self.cueLineLengths[index]))
                        .lineLimit(2)
                }
            }
        }
        .padding(.horizontal, Design.paneInset)
        .padding(.top, Design.paneInset)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .redacted(reason: .placeholder)
        .accessibilityHidden(true)
    }
}
