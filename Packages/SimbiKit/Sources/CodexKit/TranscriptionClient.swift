import Foundation
import SimbiKit

/// Client for `POST https://chatgpt.com/backend-api/transcribe`:
/// uploads WebM/Opus segments byte-identical in form to Codex
/// Desktop's own traffic, with credentials from `~/.codex/auth.json`.
/// Validated end-to-end in the M1 spike.
public struct TranscriptionClient: Sendable {
    /// What went wrong, split by what a caller should do about it.
    public enum TranscriptionError: Error, Equatable {
        /// No usable ChatGPT login. Resolves when the user signs in.
        case authUnavailable
        /// The server rejected the credentials (401/403) and refreshing them
        /// didn't help. Same recovery.
        case authRejected(status: Int)
        /// ChatGPT can't be reached: offline, DNS, dropped connection.
        case unreachable(String)
        /// The account has to wait (429).
        case rateLimited(String)
        /// The server failed or took too long. Usually an outage, but one
        /// segment can cause it too.
        case serverError(String)
        /// The server turned this segment down.
        case requestFailed(String)
        /// 2xx but no usable text in the response body.
        case malformedResponse
    }

    public static let endpoint = URL(string: "https://chatgpt.com/backend-api/transcribe")!
    public static let userAgent = "Codex Desktop/26.707.72221 (Mac OS; arm64)"
    public static let requestTimeout: TimeInterval = 60

    private let installation: CodexInstallation
    private let session: URLSession
    /// Renews the access token in `auth.json`. Tokens last days and only
    /// Codex renews them, so without this a Mac where ChatGPT wasn't opened
    /// for a while could never transcribe again.
    private let refreshCredentials: @Sendable () async throws -> Void

    public init(
        installation: CodexInstallation = .standard, session: URLSession = .shared,
        refreshCredentials: @escaping @Sendable () async throws -> Void = {}
    ) {
        self.installation = installation
        self.session = session
        self.refreshCredentials = refreshCredentials
    }

    /// Uploads one encoded segment and returns its transcription text.
    /// Single attempt — the caller owns retry/backoff policy — except that
    /// an expired access token is renewed and the upload repeated once.
    public func transcribe(webmData: Data) async throws -> String {
        guard let auth = installation.loadAuth() else {
            throw TranscriptionError.authUnavailable
        }
        do {
            return try await upload(webmData, auth: auth)
        } catch TranscriptionError.authRejected(status: 401) {
            // Another upload may have renewed it already.
            if installation.loadAuth() == auth {
                do {
                    try await refreshCredentials()
                } catch {
                    Log.codex.warning("renewing the ChatGPT sign-in failed: \(error)")
                }
            }
            guard let renewed = installation.loadAuth(), renewed != auth else {
                throw TranscriptionError.authRejected(status: 401)
            }
            return try await upload(webmData, auth: renewed)
        }
    }

    private func upload(_ webmData: Data, auth: CodexAuth) async throws -> String {
        let boundary = "simbi-\(UUID().uuidString)"
        var request = URLRequest(url: Self.endpoint, timeoutInterval: Self.requestTimeout)
        request.httpMethod = "POST"
        request.setValue("Bearer \(auth.accessToken)", forHTTPHeaderField: "Authorization")
        request.setValue(auth.accountId, forHTTPHeaderField: "ChatGPT-Account-Id")
        request.setValue("Codex Desktop", forHTTPHeaderField: "originator")
        request.setValue(Self.userAgent, forHTTPHeaderField: "User-Agent")
        request.setValue(
            "multipart/form-data; boundary=\(boundary)", forHTTPHeaderField: "Content-Type")

        var body = Data()
        body.append(Data("--\(boundary)\r\n".utf8))
        body.append(
            Data("Content-Disposition: form-data; name=\"file\"; filename=\"codex.webm\"\r\n".utf8))
        body.append(Data("Content-Type: audio/webm;codecs=opus\r\n\r\n".utf8))
        body.append(webmData)
        body.append(Data("\r\n--\(boundary)--\r\n".utf8))
        request.httpBody = body

        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch let error as URLError where error.code == .timedOut {
            throw TranscriptionError.serverError(error.localizedDescription)
        } catch {
            throw TranscriptionError.unreachable(error.localizedDescription)
        }
        guard let http = response as? HTTPURLResponse else {
            throw TranscriptionError.unreachable("no HTTP response")
        }
        if let error = Self.error(forStatus: http.statusCode, body: data) { throw error }

        struct TranscribeResponse: Decodable { let text: String }
        guard let result = try? JSONDecoder().decode(TranscribeResponse.self, from: data) else {
            throw TranscriptionError.malformedResponse
        }
        return result.text
    }

    /// The failure a response status stands for; nil for success.
    static func error(forStatus status: Int, body: Data) -> TranscriptionError? {
        if status == 200 { return nil }
        let detail = "HTTP \(status) \(String(data: body.prefix(200), encoding: .utf8) ?? "")"
        switch status {
        case 401, 403: return .authRejected(status: status)
        case 429: return .rateLimited(detail)
        case 408, 500...599: return .serverError(detail)
        default: return .requestFailed(detail)
        }
    }
}
