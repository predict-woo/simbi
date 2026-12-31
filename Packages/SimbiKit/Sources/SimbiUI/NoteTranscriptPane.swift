import SimbiKit
import SwiftUI

/// The right pane: status banners, the player bar, the transcript and the
/// floating record bar.
struct NoteTranscriptPane: View {
    @Bindable var session: NoteSession
    @State private var uploadPickerShown = false

    var body: some View {
        VStack(spacing: 0) {
            TranscriptBanners(recorder: session.recorder, importer: session.importer)
            RecordingStatusStrip(recorder: session.recorder)
            importStatusStrip
            if session.canPlay || Flags.uiPreview {
                PlaybackBar(
                    playback: session.playback, noteFolderURL: session.noteFolderURL,
                    hasTranscript: session.transcript.content != nil)
                Divider()
            }
            TranscriptView(
                model: session.transcript,
                playback: session.playback,
                onSeek: session.canPlay ? { session.playback.play(from: $0) } : nil,
                onRenameSpeaker: session.renameSpeaker,
                flash: session.citedCue,
                onUploadAudio: session.canUploadAudio ? { uploadPickerShown = true } : nil,
                uploadError: uploadErrorMessage,
                listReady: session.transcriptListReady
            )
            // Scroll position, highlights and tail-following are the note's.
            .id(session.noteFolderURL)
            .fileImporter(
                isPresented: $uploadPickerShown,
                allowedContentTypes: [.audiovisualContent]
            ) { result in
                if case .success(let url) = result {
                    session.importer.startUpload(fileURL: url)
                }
            }
            .alert("Couldn't rename the speaker", isPresented: $session.speakerRenameFailed) {
                Button("OK") {}
            } message: {
                Text("Names can't contain \u{201C}>\u{201D}, and the transcript has to be readable.")
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            // The capture bar floats over the transcript (and over the
            // empty state — it's the pane's one always-present control).
            .bottomFloatingBar { RecordingBar(recorder: session.recorder) }
        }
        .onChange(of: session.recorder.status) { session.recorderStatusChanged() }
    }

    /// A failed upload's message for the empty state (cleared by the next
    /// upload attempt).
    private var uploadErrorMessage: String? {
        if case .failed(let message) = session.importer.status { return message }
        return nil
    }

    /// Media-import status above the transcript, in the recording strip's
    /// container styling (same paddings, divider, meta type). Renders
    /// nothing while idle, exactly like RecordingStatusStrip.
    @ViewBuilder private var importStatusStrip: some View {
        if case .importing(let file, let detail) = session.importer.status {
            HStack(spacing: Design.rowGap) {
                ProgressView()
                    .controlSize(.small)
                Text(file)
                    .font(.metaSemibold)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(detail)
                    .font(.meta)
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
                // The fixer pass gets the recorder strip's sparkles
                // affordance: pulse while working, click to watch the
                // live Codex thread.
                if session.importer.fixingTranscript {
                    Button {
                        session.importer.openFixerViewer()
                    } label: {
                        Image(systemName: "sparkles")
                            .foregroundStyle(.tint)
                            .modifier(PulseEffect(active: true))
                    }
                    .buttonStyle(HoverCircleButtonStyle())
                    .help("Transcript fixer is working. Click to watch its Codex thread")
                }
            }
            .frame(maxWidth: .infinity, alignment: .trailing)
            .padding(.horizontal, Design.paneInset)
            .padding(.vertical, Design.stripPadding)
            Divider()
        }
    }
}
