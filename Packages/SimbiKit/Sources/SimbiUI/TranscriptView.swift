import AppKit
import CodexKit
import Foundation
import SimbiKit
import SwiftUI

/// One externally requested "look here" flash: a fresh
/// id per request so citing the same cue twice still re-fires.
struct CueFlash: Equatable {
    let row: Int
    let id: UUID

    init(row: Int) {
        self.row = row
        self.id = UUID()
    }
}

/// Renders the live transcript: cues with per-speaker colors, gap and
/// session markers, click-to-seek playback and speaker rename.
struct TranscriptView: View {
    let model: TranscriptModel
    /// While it plays, the cue being heard is highlighted and kept in view.
    var playback: PlaybackController?
    /// Click on a cue (timestamp or text) seeks playback there (nil =
    /// disabled, e.g. while recording).
    var onSeek: ((TimeInterval) -> Void)?
    /// Rename a speaker across the whole file (old name, new name).
    var onRenameSpeaker: ((String, String) -> Void)?
    /// Externally requested scroll-and-flash of one cue row (nil = none).
    var flash: CueFlash? = nil
    /// Empty-state "Upload Audio" action:
    /// non-nil only when the note has no recording and no import is
    /// running — an uploaded file becomes the note's recording.
    var onUploadAudio: (() -> Void)? = nil
    /// A failed upload's message, shown under the empty-state caption.
    var uploadError: String? = nil
    /// False during a note's first build stage: the cue list (one row per
    /// cue, the costliest piece on long meetings) shows skeleton rows and
    /// arrives a run-loop turn later, so a sidebar click is never stuck
    /// behind it.
    var listReady: Bool = true

    @State private var activeRow: Int?
    @State private var flashedRow: Int?
    @State private var renameTarget: RenameTarget?
    @State private var renameText = ""
    @FocusState private var renameFieldFocused: Bool

    /// Tail-following: while the user is scrolled to the
    /// bottom, new cues keep the view pinned there; once they scroll up to
    /// read something, growth must not yank them away. Tracked with
    /// `scrollPosition(id:anchor:)` — the row currently at the viewport
    /// bottom. Two prior mechanisms failed here: scroll-geometry
    /// preferences go stale (macOS doesn't re-fire them during user
    /// scrolling → the view yanked), and per-row onAppear/onDisappear
    /// crashes outright (the prior LazyVStack cache reinserts rows during
    /// NSHostingView.layout, and AppearanceEffect.didReinsert then requests
    /// a constraint update mid-layout-pass — AppKit throws).
    @State private var bottomRow: Int?

    /// Keyed by ROW, not just name — the same speaker appears on many
    /// rows, and a name-keyed binding would anchor the popover on the
    /// last row that matches instead of the one that was clicked.
    private struct RenameTarget: Identifiable {
        let name: String
        let row: Int
        var id: String { "\(row):\(name)" }
    }

    var body: some View {
        Group {
            if let content = model.content, !content.rows.isEmpty, !listReady {
                TranscriptSkeleton()
            } else if let content = model.content, !content.rows.isEmpty {
                ScrollViewReader { proxy in
                    // Native List avoids LazyVStack's estimated-height relayouts for long transcripts.
                    List {
                        ForEach(content.rows) { row in
                            // One container per row, whatever the entry: List
                            // builds only the visible rows as long as it knows
                            // each is a single view.
                            VStack(spacing: 0) {
                                entryView(row)
                            }
                            .listRowInsets(
                                EdgeInsets(
                                    // List contributes 8 pt; these restore the pane's 16 pt inset.
                                    top: Design.rowGap / 2, leading: 8,
                                    bottom: Design.rowGap / 2, trailing: 8)
                            )
                            .listRowSeparator(.hidden)
                            .listRowBackground(Color.clear)
                        }
                    }
                    .listStyle(.plain)
                    .scrollContentBackground(.hidden)
                    .contentMargins(
                        .vertical, Design.paneInset - Design.rowGap / 2,
                        for: .scrollContent
                    )
                    .scrollPosition(id: $bottomRow, anchor: .bottom)
                    // Tail-follow: only when the PREVIOUS last row was at the
                    // viewport bottom (slack of one row for a partially
                    // visible tail) — a user who scrolled up to read an
                    // earlier segment is never yanked down. `bottomRow` is
                    // nil until the first scroll; that only matters once
                    // content overflows, which is exactly when following
                    // should wait for the user to reach the bottom.
                    .onChange(of: content) { old, new in
                        guard new.rows.count > old.rows.count,
                            old.rows.count <= 1
                                || (bottomRow ?? -1) >= old.rows[old.rows.count - 2].id
                        else { return }
                        bottomRow = new.rows.last?.id
                    }
                    .background {
                        if let playback {
                            PlaybackFollower(
                                playback: playback, content: content, activeRow: $activeRow)
                        }
                    }
                    // Follow playback: keep the highlighted cue in view.
                    .onChange(of: activeRow) { _, row in
                        guard let row else { return }
                        withAnimation(Design.Anim.standard) {
                            proxy.scrollTo(row, anchor: .center)
                        }
                    }
                    // Citation flash: center the cited cue and tint it
                    // briefly. The clear timer is keyed to the flash id via
                    // .task(id:), so a newer flash (fresh CueFlash id even
                    // for the same row) cancels the old timer mid-sleep —
                    // Task.sleep throws on cancellation, so a superseded
                    // timer never reaches the clear line and can't cut the
                    // newer flash short.
                    .onChange(of: flash) { _, flash in
                        guard let flash else { return }
                        withAnimation(Design.Anim.standard) {
                            proxy.scrollTo(flash.row, anchor: .center)
                        }
                        flashedRow = flash.row
                    }
                    .task(id: flash) {
                        guard flash != nil else { return }
                        try? await Task.sleep(for: .seconds(1.5))
                        guard !Task.isCancelled else { return }
                        flashedRow = nil
                    }
                    .safeAreaInset(edge: .top, spacing: 0) {
                        if model.isInvalid {
                            StatusBanner(
                                message:
                                    "Transcript is being rewritten. Showing the last good version.")
                        }
                    }
                }
            } else if model.isInvalid {
                ContentUnavailableView(
                    "Transcript Can't Be Read", systemImage: "exclamationmark.triangle",
                    description: Text(
                        "transcript.vtt in this note's folder is damaged. The recording itself is not affected."))
            } else {
                ContentUnavailableView {
                    Label("No Recording", systemImage: "waveform")
                } description: {
                    VStack(spacing: Design.innerGap) {
                        Text("Press Record to capture the room")
                        Text("Simbi transcribes and labels each speaker as they talk.")
                        if CodexSetupModel.shared.state == .notInstalled {
                            Text("Transcription needs the ChatGPT app. See the sidebar footer.")
                                .foregroundStyle(Color.statusWarning)
                        }
                        if let uploadError {
                            Text(uploadError)
                                .foregroundStyle(Color.statusWarning)
                        }
                    }
                } actions: {
                    if let onUploadAudio {
                        Button {
                            onUploadAudio()
                        } label: {
                            Label("Upload Audio", systemImage: "square.and.arrow.up")
                        }
                        .help("Import an existing audio or video file as this note's recording")
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func entryView(_ row: TranscriptContent.Row) -> some View {
        let slot = row.speakerSlot
        switch row.entry {
        case .cue(_, let start, _, let speaker, let text, let continuation):
            VStack(alignment: .leading, spacing: Design.innerGap) {
                HStack(spacing: 8) {
                    Button {
                        renameText = speaker
                        renameTarget = RenameTarget(name: speaker, row: row.id)
                    } label: {
                        SpeakerChip(name: speaker, color: Design.speakerColor(slot: slot))
                    }
                    .buttonStyle(.plain)
                    .disabled(onRenameSpeaker == nil)
                    .help("Rename this speaker across the transcript")
                    .popover(
                        item: Binding(
                            get: { renameTarget?.row == row.id ? renameTarget : nil },
                            set: { if $0 == nil { renameTarget = nil } })
                    ) { target in
                        renamePopover(target: target)
                    }
                    Button {
                        onSeek?(start)
                    } label: {
                        Text(Design.time(start))
                            .font(.metaMono)
                            .foregroundStyle(.tertiary)
                    }
                    .buttonStyle(.plain)
                    .disabled(onSeek == nil)
                    .help("Play from here")
                    if continuation {
                        Image(systemName: "arrow.turn.down.right")
                            .font(.micro)
                            .foregroundStyle(.quaternary)
                            .help("Continues across a session break")
                    }
                }
                // Click a sentence to play from it. Not selectable text:
                // on macOS the selection view consumes every click, so
                // tap-to-play and drag-to-select can't coexist — the
                // context menu keeps the text copyable instead.
                Text(text)
                    .font(.body)
                    .lineSpacing(2.5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
                    .onTapGesture { onSeek?(start) }
                    .help(onSeek != nil ? "Play from this line" : "")
                    .contextMenu {
                        Button("Copy") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(text, forType: .string)
                        }
                    }
            }
            .hoverFill(
                RoundedRectangle(cornerRadius: Design.Radius.row),
                horizontalBleed: 8, verticalBleed: 4,
                enabled: onSeek != nil
            )
            // Playing-now highlight in the cue's speaker color, bleeding
            // slightly past the row bounds without affecting layout.
            .background {
                if row.id == activeRow || row.id == flashedRow {
                    RoundedRectangle(cornerRadius: Design.Radius.row)
                        .fill(Design.speakerTint(slot: slot))
                        .padding(.horizontal, -8)
                        .padding(.vertical, -4)
                }
            }
        case .gap(let start, let end):
            Text("\(Int((end - start).rounded())) s of silence")
                .font(.micro)
                .foregroundStyle(.tertiary)
                .frame(maxWidth: .infinity, alignment: .center)
        case .sessionStart(let n, let wallClock, _):
            HStack(spacing: 10) {
                hairline
                Text("Session \(n) · \(wallClock.formatted(date: .omitted, time: .shortened))")
                    .font(.meta)
                    .foregroundStyle(.secondary)
                    .fixedSize()
                hairline
            }
            .padding(.vertical, 4)
        case .sessionEnd:
            EmptyView()
        }
    }

    /// Deliberately fainter than the shared `Hairline` — a session break
    /// is background texture, not a pane boundary.
    private var hairline: some View {
        Rectangle()
            .fill(.quaternary)
            .frame(height: 1)
            .frame(maxWidth: .infinity)
    }

    private func renamePopover(target: RenameTarget) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Rename \(target.name) everywhere")
                .font(.body.weight(.semibold))
            TextField("Name", text: $renameText)
                .textFieldStyle(.roundedBorder)
                .frame(width: 200)
                .focused($renameFieldFocused)
                .onSubmit { submitRename(target: target) }
                .onAppear { renameFieldFocused = true }
                // Reset on close: a stale `true` would make the next
                // presentation's `= true` a no-op and leave focus outside
                // the popover (found by the M7 UI verification worker).
                .onDisappear { renameFieldFocused = false }
            HStack {
                Spacer()
                Button("Cancel") { renameTarget = nil }
                Button("Rename") { submitRename(target: target) }
                    .keyboardShortcut(.defaultAction)
                    .disabled(
                        renameText.trimmingCharacters(in: .whitespaces).isEmpty
                            || renameText == target.name)
            }
        }
        .padding(12)
        // The popover is its own focus scope; make the field its default
        // focus in addition to the onAppear set (initial-focus timing on
        // popover child windows is racy otherwise).
        .defaultFocus($renameFieldFocused, true)
    }

    private func submitRename(target: RenameTarget) {
        let name = renameText.trimmingCharacters(in: .whitespaces)
        guard !name.isEmpty, name != target.name else { return }
        onRenameSpeaker?(target.name, name)
        renameTarget = nil
    }
}

/// Tracks which cue is being heard. A view of its own because the playback
/// position changes ten times a second and the row only every few seconds:
/// just this re-evaluates in between, not the list.
private struct PlaybackFollower: View {
    let playback: PlaybackController
    let content: TranscriptContent
    @Binding var activeRow: Int?

    var body: some View {
        let row = playback.isPlaying ? content.row(at: playback.position) : nil
        Color.clear
            .onChange(of: row, initial: true) { activeRow = row }
    }
}
