import Foundation

/// What Simbi's Codex jobs need from the app-server. `AppServerClient` is
/// the real one; tests script their own.
public protocol CodexServer: Sendable {
    /// Sends one request and returns the raw JSON of its `result`.
    @discardableResult
    func request(method: String, params: [String: any Sendable]) async throws -> Data

    /// The server's notifications for `methods`, in the order it sent them,
    /// plus `.connectionLost`. Ending the iteration ends the subscription.
    func events(of methods: Set<String>) async -> AsyncStream<CodexServerEvent>
}

public enum CodexServerEvent: Sendable {
    /// `params` is the raw JSON of the notification's params object.
    case notification(method: String, params: Data)
    /// The server went away. Whatever turns were running on it never
    /// complete; the next request starts a new server.
    case connectionLost
}

/// `turn/completed`, reduced to what a job needs to know.
struct CodexTurnEnd: Equatable {
    static let method = "turn/completed"

    let threadId: String
    let turnId: String?
    /// Why the turn didn't run to its end (usage limit, offline, stopped);
    /// nil when it did.
    let failure: String?

    init?(params: Data) {
        struct Params: Decodable {
            struct Turn: Decodable {
                struct Failure: Decodable { let message: String }
                let id: String?
                let status: String?
                let error: Failure?
            }
            let threadId: String
            let turn: Turn?
        }
        guard let params = try? JSONDecoder().decode(Params.self, from: params) else { return nil }
        threadId = params.threadId
        turnId = params.turn?.id
        let status = params.turn?.status ?? "completed"
        failure = status == "completed" ? nil : params.turn?.error?.message ?? status
    }
}
