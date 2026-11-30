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
/// rounded, static shapes standing exactly where the real note's elements
/// land (player bar, session divider, cue rows; tab strip, heading,
/// paragraphs, bullets), titled with the clicked note, so the previous
/// note's content never lingers and the real note replaces it in place.
/// The same shape for every note (skeleton direction A, 2026-11-30), and
/// static on purpose: an animation would stall while the real note builds.
struct NoteSkeletonView: View {
    let title: String

    var body: some View {
        NoteSplit(editor: { EditorSkeleton() }, transcript: { transcriptPane })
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

    private var transcriptPane: some View {
        VStack(spacing: 0) {
            PlayerBarSkeleton()
            Divider()
            TranscriptSkeleton()
        }
        // The real transcript pane's surface, so the pane doesn't change
        // shade when the note lands.
        .background(.background.secondary)
    }
}

/// Placeholder cue rows: the transcript pane while its note is loading,
/// and the cue list's stand-in during a note's first build stage. Mirrors
/// `TranscriptView`'s rows: a session divider, then per cue a speaker dot,
/// name and time on the meta line and 1–3 body lines, the last one short.
struct TranscriptSkeleton: View {
    private struct Cue {
        let nameWidth: CGFloat
        let lines: [CGFloat]
    }

    /// Varied enough to read as speech: alternating speakers, one- to
    /// three-line cues, a short last line. Fills a tall pane; the rest is
    /// clipped.
    private static let cues: [Cue] = [
        Cue(nameWidth: 52, lines: [0.94, 0.71]),
        Cue(nameWidth: 44, lines: [0.88, 0.93, 0.38]),
        Cue(nameWidth: 52, lines: [0.62]),
        Cue(nameWidth: 44, lines: [0.96, 0.57]),
        Cue(nameWidth: 52, lines: [0.90, 0.84]),
        Cue(nameWidth: 44, lines: [0.30]),
        Cue(nameWidth: 52, lines: [0.92, 0.86, 0.64]),
        Cue(nameWidth: 44, lines: [0.91, 0.48]),
        Cue(nameWidth: 52, lines: [0.85]),
        Cue(nameWidth: 44, lines: [0.95, 0.90, 0.52]),
        Cue(nameWidth: 52, lines: [0.78, 0.44]),
        Cue(nameWidth: 44, lines: [0.66]),
    ]

    var body: some View {
        // Overlaid on a flexible clear base so the column (taller than most
        // panes) never asks for its full height and pushes the player bar
        // above it out of view; the overflow is clipped instead.
        Color.clear
            .overlay(alignment: .topLeading) {
                VStack(alignment: .leading, spacing: Design.rowGap) {
                    sessionDivider
                    ForEach(Self.cues.indices, id: \.self) { index in
                        cueRow(Self.cues[index])
                    }
                }
                .padding(.horizontal, Design.paneInset)
                // `TranscriptView`'s list content margin.
                .padding(.top, Design.paneInset - Design.rowGap / 2)
            }
            .clipped()
            .accessibilityHidden(true)
    }

    /// `TranscriptView`'s session-start row: faint rules around a meta label.
    private var sessionDivider: some View {
        HStack(spacing: 10) {
            Rectangle().fill(.quaternary).frame(height: 1)
            SkeletonCapsule(width: 78, height: SkeletonMetrics.metaCapsule)
            Rectangle().fill(.quaternary).frame(height: 1)
        }
        // The real row's 4 pt padding plus its list-row inset below
        // (measured against a rendered transcript).
        .padding(.top, 4)
        .padding(.bottom, 8)
    }

    private func cueRow(_ cue: Cue) -> some View {
        VStack(alignment: .leading, spacing: Design.innerGap) {
            SkeletonLineHeight(font: .meta) {
                HStack(spacing: 8) {
                    HStack(spacing: Design.iconGap) {
                        Circle()
                            .fill(Color.trackFill)
                            .frame(width: Design.dotSize, height: Design.dotSize)
                        SkeletonCapsule(width: cue.nameWidth, height: SkeletonMetrics.metaCapsule)
                    }
                    SkeletonCapsule(width: 22, height: SkeletonMetrics.metaCapsule)
                }
            }
            // `TranscriptView`'s cue text runs `.lineSpacing(2.5)`.
            VStack(alignment: .leading, spacing: SkeletonMetrics.cueLineSpacing) {
                ForEach(cue.lines.indices, id: \.self) { line in
                    SkeletonTextLine(
                        fraction: cue.lines[line], font: .body,
                        capsuleHeight: SkeletonMetrics.bodyCapsule)
                }
            }
        }
    }
}

/// `PlaybackBar`'s row: play button, position, scrubber track, total,
/// copy button, at the bar's own spacing and padding.
private struct PlayerBarSkeleton: View {
    var body: some View {
        HStack(spacing: 10) {
            button
            SkeletonCapsule(width: 24, height: SkeletonMetrics.metaCapsule)
            Capsule()
                .fill(Color.trackFill)
                .frame(height: SkeletonMetrics.trackHeight)
                .frame(maxWidth: .infinity)
            SkeletonCapsule(width: 28, height: SkeletonMetrics.metaCapsule)
            button
        }
        .padding(.horizontal, Design.paneInset)
        .padding(.vertical, Design.stripPadding)
        .accessibilityHidden(true)
    }

    /// A `HoverCircleButtonStyle` icon button: the icon's footprint plus
    /// the style's inset.
    private var button: some View {
        Circle()
            .fill(Color.trackFill)
            .frame(width: SkeletonMetrics.iconSize, height: SkeletonMetrics.iconSize)
            .padding(Design.stripPadding)
    }
}

/// The editor pane: `EditorTabStrip`'s row (two labels, the selected one
/// underlined), then at the editor inset a title, a paragraph, a section
/// heading, a short bullet list, and another paragraph, at the markdown
/// engine's real heading sizes, list indent, and line heights.
private struct EditorSkeleton: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            tabStrip
            Color.clear
                .overlay(alignment: .topLeading) {
                    document
                        .padding(.horizontal, Design.editorInset)
                        .padding(.top, SkeletonMetrics.editorTopInset)
                }
                .clipped()
        }
        .accessibilityHidden(true)
    }

    private var document: some View {
        VStack(alignment: .leading, spacing: 0) {
            SkeletonTextLine(
                fraction: 0.62, font: SkeletonMetrics.headingFont(level: 1),
                capsuleHeight: SkeletonMetrics.titleCapsule
            )
            .padding(.bottom, Design.rowGap * 2)
            paragraph([0.97, 0.93, 0.95, 0.58])
                .padding(.bottom, Design.rowGap * 2)
            SkeletonTextLine(
                fraction: 0.34, font: SkeletonMetrics.headingFont(level: 2),
                capsuleHeight: SkeletonMetrics.sectionCapsule
            )
            .padding(.bottom, Design.rowGap)
            bullet([0.86, 0.52])
            bullet([0.90, 0.74, 0.40])
            bullet([0.68])
                .padding(.bottom, Design.rowGap * 2)
            paragraph([0.95, 0.88, 0.41])
        }
    }

    private var tabStrip: some View {
        HStack(spacing: Design.paneInset) {
            tabLabel(width: 52, selected: true)
            tabLabel(width: 58, selected: false)
            Spacer()
        }
        .padding(.horizontal, Design.paneInset)
        .padding(.vertical, Design.stripPadding)
    }

    /// `EditorTabStrip`'s label: a body-size word with vertical padding,
    /// the selected one underlined.
    private func tabLabel(width: CGFloat, selected: Bool) -> some View {
        SkeletonLineHeight(font: .body) {
            SkeletonCapsule(width: width, height: SkeletonMetrics.bodyCapsule)
        }
        .frame(width: width)
        .padding(.vertical, Design.innerGap)
        .overlay(alignment: .bottom) {
            if selected {
                Capsule()
                    .fill(Color.trackFill)
                    .frame(height: Design.tabUnderlineHeight)
            }
        }
    }

    private func paragraph(_ lines: [CGFloat]) -> some View {
        VStack(alignment: .leading, spacing: SkeletonMetrics.editorLineSpacing) {
            ForEach(lines.indices, id: \.self) { index in
                SkeletonTextLine(
                    fraction: lines[index], font: SkeletonMetrics.editorFont,
                    capsuleHeight: SkeletonMetrics.editorCapsule)
            }
        }
    }

    /// A first-level list item: the engine indents the marker one level
    /// and wraps the text under its first line.
    private func bullet(_ lines: [CGFloat]) -> some View {
        HStack(alignment: .top, spacing: Design.stripPadding) {
            SkeletonLineHeight(font: SkeletonMetrics.editorFont) {
                Circle()
                    .fill(Color.trackFill)
                    .frame(width: SkeletonMetrics.bulletSize, height: SkeletonMetrics.bulletSize)
            }
            .frame(width: SkeletonMetrics.bulletSize)
            paragraph(lines)
        }
        .padding(.leading, SkeletonMetrics.listIndent)
    }
}

/// Skeleton sizes, each derived from the real element it stands in for.
/// Capsule heights are ~65% of their font's size so a capsule reads as a
/// line of that tier; everything else is the real control's footprint.
private enum SkeletonMetrics {
    /// `.meta` (11 pt): speaker names, timestamps, session label.
    static let metaCapsule: CGFloat = 7
    /// `.body` (13 pt): cue text, tab labels.
    static let bodyCapsule: CGFloat = 9
    /// `Design.editorFontSize` (15 pt): the note's own text.
    static let editorCapsule: CGFloat = 10
    /// The note's body text: `MarkdownEditor` sets the engine's base size.
    static let editorFont = Font.system(size: Design.editorFontSize)
    /// A `#` title line (2× the base size) and a `##` section line (1.5×).
    static let titleCapsule: CGFloat = 19
    static let sectionCapsule: CGFloat = 14
    /// swift-markdown-engine's defaults: `HeadingStyle.fontMultipliers`
    /// (2.0, 1.5 for levels 1 and 2), bold; `ListStyle.indentPerLevel`.
    static func headingFont(level: Int) -> Font {
        .system(size: Design.editorFontSize * (level == 1 ? 2.0 : 1.5), weight: .bold)
    }
    static let listIndent: CGFloat = 27.5
    /// `PlaybackBar`'s icon buttons: the symbol's footprint (the bar's
    /// own `.frame(width: 14)` icons render ~16 pt tall).
    static let iconSize: CGFloat = 16
    /// `TranscriptView`'s cue text `.lineSpacing(2.5)`.
    static let cueLineSpacing: CGFloat = 2.5
    /// `MarkdownEditor`'s `textInsets` vertical inset.
    static let editorTopInset: CGFloat = 20
    /// The editor's TextKit lines run ~1 pt taller than a SwiftUI `Text`
    /// line at the same 15 pt size (measured: 20 pt vs 19 pt pitch).
    static let editorLineSpacing: CGFloat = 1
    /// `Slider` track at `.small` control size.
    static let trackHeight: CGFloat = 4
    /// A markdown list bullet at the editor's size.
    static let bulletSize: CGFloat = 5
}

/// Lays `content` out on one line of `font`: the line's real height comes
/// from a hidden `Text`, content is leading-aligned and vertically centered.
private struct SkeletonLineHeight<Content: View>: View {
    let font: Font
    @ViewBuilder let content: () -> Content

    var body: some View {
        Text(verbatim: "X")
            .font(font)
            .hidden()
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .leading, content: content)
    }
}

/// A rounded placeholder shape: one fill for every skeleton element.
private struct SkeletonCapsule: View {
    let width: CGFloat?
    let height: CGFloat

    var body: some View {
        Capsule()
            .fill(Color.trackFill)
            .frame(width: width, height: height)
    }
}

/// One line of text in `font`: the real line's height (from a hidden
/// `Text`), with a centered capsule spanning `fraction` of the width.
private struct SkeletonTextLine: View {
    let fraction: CGFloat
    let font: Font
    let capsuleHeight: CGFloat

    var body: some View {
        Text(verbatim: "X")
            .font(font)
            .hidden()
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .leading) {
                GeometryReader { geo in
                    SkeletonCapsule(width: geo.size.width * fraction, height: capsuleHeight)
                        .frame(maxHeight: .infinity)
                }
            }
    }
}
