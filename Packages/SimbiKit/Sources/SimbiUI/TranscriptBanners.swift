import AppKit
import SimbiAudio
import SimbiKit
import SwiftUI

/// The banners stacked at the top of the transcript pane: everything that
/// keeps this note from being recorded or transcribed the way it should be.
struct TranscriptBanners: View {
    let recorder: RecordingController
    let importer: ImportController

    var body: some View {
        if let codexMessage {
            StatusBanner(message: codexMessage)
            Divider()
        }
        if let holdMessage {
            StatusBanner(message: holdMessage)
            Divider()
        }
        if let modelMessage {
            StatusBanner(message: modelMessage, icon: "arrow.down.circle")
            Divider()
        }
        if let microphoneMessage {
            StatusBanner(message: microphoneMessage, icon: "mic.slash")
            Divider()
        }
        if let systemAudioMessage {
            StatusBanner(
                message: systemAudioMessage,
                icon: "speaker.slash.fill",
                actionTitle: "Open System Settings"
            ) {
                if let url = URL(
                    string:
                        "x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture"
                ) {
                    NSWorkspace.shared.open(url)
                }
            }
            Divider()
        }
    }

    /// Recording works without Codex, but transcription and agent features
    /// need the ChatGPT app and a sign-in. Observes the shared model, so the
    /// banner clears live on sign-in (and `SIMBI_UI_PREVIEW_CODEX` forces
    /// any state for screenshots).
    private var codexMessage: String? {
        switch CodexSetupModel.shared.state {
        case .notInstalled:
            "ChatGPT app not found. Transcription and Codex features are disabled."
        case .signedOut:
            "Not signed in to ChatGPT. Transcription will queue on disk until you sign in."
        case .connected:
            nil
        }
    }

    /// Transcription is standing still although Codex looks set up.
    private var holdMessage: String? {
        guard codexMessage == nil else { return nil }
        switch recorder.transcription.hold ?? importer.hold {
        case .signedOut:
            return
                "ChatGPT needs you to sign in again. Open the ChatGPT app, then transcription continues by itself."
        case .offline:
            return
                "Can't reach ChatGPT. The audio is saved, and transcription continues once you're back online."
        case .serverBusy:
            return
                "ChatGPT isn't taking requests right now. The audio is saved, and transcription continues by itself."
        case .cannotSave:
            return
                "The transcript can't be saved. Check that your disk has free space."
        case nil:
            return nil
        }
    }

    /// Record is waiting on the speaker model: a first download, or the
    /// Neural Engine compile after an app or macOS update. Nothing is being
    /// captured yet, so say so instead of leaving a silent disabled button.
    private var modelMessage: String? {
        guard recorder.status == .preparing else { return nil }
        switch SpeechModelPool.warmupState.phase {
        case .ready:
            return nil
        case .downloading(let fraction, _):
            return "Getting the speaker model ready (\(Int(fraction * 100))%). Recording starts when it finishes."
        case .idle, .failed:
            return "Getting the speaker model ready. Recording starts when it finishes."
        }
    }

    /// Preview pins the denied state so the banner can be screenshotted.
    private var systemAudioMessage: String? {
        Flags.uiPreview
            ? "System audio capture was denied. Recording the mic only."
            : recorder.systemAudioFailure
    }

    private var microphoneMessage: String? {
        guard recorder.status == .recording else { return nil }
        if recorder.interruptedSources.contains(.microphone) {
            return "The microphone stopped delivering sound. Simbi is reconnecting it."
        }
        if recorder.usingFallbackMic {
            return "Selected microphone isn't connected. Using the system default."
        }
        return nil
    }
}
