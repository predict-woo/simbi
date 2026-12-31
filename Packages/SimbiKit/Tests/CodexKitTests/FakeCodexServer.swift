import Foundation
import Testing

@testable import CodexKit

/// A scripted app-server: answers every request (a made-up id where the real
/// one returns one), remembers what was asked, and sends the events a test
/// tells it to.
actor FakeCodexServer: CodexServer {
    struct Refused: Error {}
    struct Request {
        let method: String
        let threadId: String?
        let text: String?
        let turnId: String?
    }

    private(set) var requests: [Request] = []
    private var refusals: [String: Int] = [:]
    private var turnEnds: [(status: String, error: String?, reply: String?)] = []
    private var threads = 0
    private var turns = 0
    private var subscribers: [(methods: Set<String>, events: AsyncStream<CodexServerEvent>.Continuation)] = []

    /// The next `count` requests for `method` fail.
    func refuse(_ method: String, count: Int = 1) { refusals[method] = count }

    /// The next turn is over before `turn/start` even returns.
    func endNextTurnAtOnce(status: String = "completed", error: String? = nil, reply: String? = nil) {
        turnEnds.append((status, error, reply))
    }

    func requests(_ method: String) -> [Request] { requests.filter { $0.method == method } }

    func request(method: String, params: [String: any Sendable]) async throws -> Data {
        let input = (params["input"] as? [[String: any Sendable]])?.first
        requests.append(
            Request(
                method: method, threadId: params["threadId"] as? String,
                text: input?["text"] as? String, turnId: params["turnId"] as? String))
        if let left = refusals[method], left > 0 {
            refusals[method] = left - 1
            throw Refused()
        }
        switch method {
        case "thread/start":
            threads += 1
            return Data(#"{"thread": {"id": "thread-\#(threads)"}}"#.utf8)
        case "turn/start":
            turns += 1
            if !turnEnds.isEmpty {
                let end = turnEnds.removeFirst()
                if let reply = end.reply { say(reply) }
                endTurn(status: end.status, error: end.error)
            }
            return Data(#"{"turn": {"id": "turn-\#(turns)"}}"#.utf8)
        default:
            return Data("{}".utf8)
        }
    }

    func events(of methods: Set<String>) -> AsyncStream<CodexServerEvent> {
        let (stream, events) = AsyncStream.makeStream(of: CodexServerEvent.self)
        subscribers.append((methods, events))
        return stream
    }

    /// Ends the newest turn.
    func endTurn(status: String = "completed", error: String? = nil) {
        let failure = error.map { #", "error": {"message": "\#($0)"}"# } ?? ""
        send(
            "turn/completed",
            #"{"threadId": "thread-\#(threads)", "turn": {"id": "turn-\#(turns)", "status": "\#(status)"\#(failure)}}"#)
    }

    /// The agent's message in the newest thread.
    func say(_ text: String) {
        send(
            "item/completed",
            #"{"threadId": "thread-\#(threads)", "item": {"type": "agentMessage", "text": "\#(text)"}}"#)
    }

    func loseConnection() {
        for subscriber in subscribers { subscriber.events.yield(.connectionLost) }
    }

    private func send(_ method: String, _ params: String) {
        for subscriber in subscribers where subscriber.methods.contains(method) {
            subscriber.events.yield(.notification(method: method, params: Data(params.utf8)))
        }
    }
}

/// Waits for something that happens in the background, without a fixed
/// sleep: passes as soon as `condition` holds, ends the test after `timeout`.
/// The timeout is generous because CI's few cores are busy for many seconds.
func eventually(
    timeout: Duration = .seconds(60), sourceLocation: SourceLocation = #_sourceLocation,
    _ condition: () async throws -> Bool
) async throws {
    let deadline = ContinuousClock.now.advanced(by: timeout)
    while try await !condition() {
        try #require(
            ContinuousClock.now < deadline, "timed out waiting", sourceLocation: sourceLocation)
        try await Task.sleep(for: .milliseconds(10))
    }
}
