import Foundation
import Testing

@testable import CodexKit

/// Answers URLSession requests from a script instead of the network. The
/// script is static because URLSession creates the protocol itself, so the
/// suite using it is serialized.
private final class ScriptedHTTP: URLProtocol, @unchecked Sendable {
    enum Reply {
        case status(Int, String)
        case failure(URLError.Code)
    }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var replies: [Reply] = []
    nonisolated(unsafe) private static var tokens: [String] = []

    static func script(_ replies: Reply...) {
        lock.withLock {
            self.replies = replies
            tokens = []
        }
    }
    /// The Authorization header of every request so far.
    static var seenTokens: [String] { lock.withLock { tokens } }

    static var session: URLSession {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ScriptedHTTP.self]
        return URLSession(configuration: configuration)
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}
    override func startLoading() {
        let reply = Self.lock.withLock {
            Self.tokens.append(request.value(forHTTPHeaderField: "Authorization") ?? "")
            return Self.replies.removeFirst()
        }
        switch reply {
        case .status(let status, let body):
            let response = HTTPURLResponse(
                url: request.url!, statusCode: status, httpVersion: nil, headerFields: nil)!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(body.utf8))
            client?.urlProtocolDidFinishLoading(self)
        case .failure(let code):
            client?.urlProtocol(self, didFailWithError: URLError(code))
        }
    }
}

@Suite("TranscriptionClient", .serialized)
struct TranscriptionClientTests {
    private typealias Failure = TranscriptionClient.TranscriptionError

    private func makeHome(token: String? = "old") throws -> CodexInstallation {
        let home = FileManager.default.temporaryDirectory
            .appending(path: "simbi-codex-home-\(UUID().uuidString)", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
        let installation = CodexInstallation(
            binaryURL: home.appending(path: "codex"), codexHomeURL: home)
        if let token { try Self.signIn(installation, token: token) }
        return installation
    }

    private static func signIn(_ installation: CodexInstallation, token: String) throws {
        try Data(
            #"{"auth_mode": "chatgpt", "tokens": {"access_token": "\#(token)", "account_id": "a"}}"#.utf8
        ).write(to: installation.authFileURL)
    }

    @Test("an expired token is renewed and the upload repeated")
    func renewsExpiredToken() async throws {
        let installation = try makeHome()
        defer { try? FileManager.default.removeItem(at: installation.codexHomeURL) }
        ScriptedHTTP.script(.status(401, ""), .status(200, #"{"text": "hello"}"#))
        let client = TranscriptionClient(
            installation: installation, session: ScriptedHTTP.session,
            refreshCredentials: { try Self.signIn(installation, token: "new") })
        #expect(try await client.transcribe(webmData: Data([1])) == "hello")
        #expect(ScriptedHTTP.seenTokens == ["Bearer old", "Bearer new"])
    }

    @Test("a token that can't be renewed asks for a sign-in, after one try")
    func unrenewableToken() async throws {
        let installation = try makeHome()
        defer { try? FileManager.default.removeItem(at: installation.codexHomeURL) }
        ScriptedHTTP.script(.status(401, ""))
        let client = TranscriptionClient(
            installation: installation, session: ScriptedHTTP.session,
            refreshCredentials: { throw URLError(.notConnectedToInternet) })
        await #expect(throws: Failure.authRejected(status: 401)) {
            try await client.transcribe(webmData: Data([1]))
        }
    }

    @Test("signed out never reaches the network")
    func signedOut() async throws {
        let installation = try makeHome(token: nil)
        defer { try? FileManager.default.removeItem(at: installation.codexHomeURL) }
        ScriptedHTTP.script()
        let client = TranscriptionClient(
            installation: installation, session: ScriptedHTTP.session)
        await #expect(throws: Failure.authUnavailable) {
            try await client.transcribe(webmData: Data([1]))
        }
        #expect(ScriptedHTTP.seenTokens.isEmpty)
    }

    @Test("being offline is told apart from a server that takes too long")
    func networkFailures() async throws {
        let installation = try makeHome()
        defer { try? FileManager.default.removeItem(at: installation.codexHomeURL) }
        let client = TranscriptionClient(
            installation: installation, session: ScriptedHTTP.session)

        ScriptedHTTP.script(.failure(.notConnectedToInternet))
        do {
            _ = try await client.transcribe(webmData: Data([1]))
            Issue.record("expected a failure")
        } catch Failure.unreachable {}

        ScriptedHTTP.script(.failure(.timedOut))
        do {
            _ = try await client.transcribe(webmData: Data([1]))
            Issue.record("expected a failure")
        } catch Failure.serverError {}
    }

    @Test("every status maps to what the caller should do about it")
    func statuses() {
        func error(_ status: Int) -> Failure? {
            TranscriptionClient.error(forStatus: status, body: Data("x".utf8))
        }
        #expect(error(200) == nil)
        #expect(error(401) == .authRejected(status: 401))
        #expect(error(403) == .authRejected(status: 403))
        #expect(error(429) == .rateLimited("HTTP 429 x"))
        #expect(error(503) == .serverError("HTTP 503 x"))
        #expect(error(408) == .serverError("HTTP 408 x"))
        #expect(error(413) == .requestFailed("HTTP 413 x"))
    }
}
