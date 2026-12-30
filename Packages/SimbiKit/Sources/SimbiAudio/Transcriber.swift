import CodexKit
import Foundation

/// Transcription backend. The real implementation uploads to
/// `backend-api/transcribe`; tests script their own fakes.
public protocol Transcriber: Sendable {
    /// Returns the transcription text for one encoded WebM/Opus segment.
    /// Single attempt; the pipeline owns retry/backoff.
    func transcribe(webmFile: URL) async throws -> String
}

/// The production transcriber: Codex-credentialed uploads.
public struct CodexTranscriber: Transcriber {
    private let client: TranscriptionClient

    /// `appServer` renews an expired ChatGPT sign-in.
    public init(appServer: AppServerClient) {
        client = TranscriptionClient(refreshCredentials: {
            try await appServer.refreshCredentials()
        })
    }

    public func transcribe(webmFile: URL) async throws -> String {
        try await client.transcribe(webmData: Data(contentsOf: webmFile))
    }
}
