import CodexKit
import Foundation
import SimbiAudio
import SimbiKit

/// App-lifetime Codex services: one long-lived app-server child shared by
/// every note's worker threads.
enum CodexServices {
    static let appServer = AppServerClient()

    static func transcriber() -> Transcriber {
        CodexTranscriber(appServer: appServer)
    }

    /// The transcript fixer for one recording or import, set up from
    /// settings.json and FIXER.md as they are now; nil when it's turned off.
    static func fixer(noteFolderURL: URL) -> TranscriptFixer? {
        let settings = SimbiSettings.current()
        guard settings.transcriptFixerEnabled else { return nil }
        let choice = settings[.fixer]
        return TranscriptFixer(
            noteFolderURL: noteFolderURL, client: appServer,
            model: choice.model, effort: choice.effort,
            instructions: AgentInstructions.fixer.resolve(homeRootURL: SimbiHome().rootURL))
    }
}
