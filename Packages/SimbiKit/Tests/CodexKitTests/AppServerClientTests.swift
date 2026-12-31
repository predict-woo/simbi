import Foundation
import Network
import Testing

@testable import CodexKit

/// A stand-in for `codex app-server`: a websocket server in this process,
/// and a script in place of the binary that prints its address the way the
/// real one does.
private final class StandInServer: @unchecked Sendable {
    let installation: CodexInstallation
    private let listener: NWListener
    private let queue = DispatchQueue(label: "stand-in-server")
    private var connections: [NWConnection] = []
    private var received: [(method: String, params: [String: Any])] = []
    private var silent: Set<String> = []

    init() async throws {
        let home = FileManager.default.temporaryDirectory
            .appending(path: "simbi-stand-in-\(UUID().uuidString)", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
        installation = CodexInstallation(
            binaryURL: home.appending(path: "codex"), codexHomeURL: home)

        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        parameters.defaultProtocolStack.applicationProtocols.insert(
            NWProtocolWebSocket.Options(), at: 0)
        listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { [unowned self] connection in
            connections.append(connection)
            connection.start(queue: queue)
            receive(on: connection)
        }
        let (ready, continuation) = AsyncStream.makeStream(of: Void.self)
        listener.stateUpdateHandler = { if case .ready = $0 { continuation.yield() } }
        listener.start(queue: queue)
        for await _ in ready { break }

        let script = """
            #!/bin/sh
            echo "  listening on: ws://127.0.0.1:\(listener.port!.rawValue)" >&2
            exec sleep 60
            """
        try Data(script.utf8).write(to: installation.binaryURL)
        try FileManager.default.setAttributes(
            [.posixPermissions: 0o755], ofItemAtPath: installation.binaryURL.path)
    }

    func tearDown() {
        listener.cancel()
        dropConnections()
        try? FileManager.default.removeItem(at: installation.codexHomeURL)
    }

    func signIn(account: String) throws {
        try Data(
            #"{"auth_mode": "chatgpt", "tokens": {"access_token": "t", "account_id": "\#(account)"}}"#.utf8
        ).write(to: installation.authFileURL)
    }

    func ignore(_ method: String) { queue.sync { _ = silent.insert(method) } }

    func dropConnections() {
        queue.sync {
            for connection in connections { connection.forceCancel() }
            connections = []
        }
    }

    func count(_ method: String) -> Int {
        queue.sync { received.count { $0.method == method } }
    }

    var refreshes: [Bool] {
        queue.sync {
            received.filter { $0.method == "account/read" }
                .compactMap { $0.params["refreshToken"] as? Bool }
        }
    }

    private func receive(on connection: NWConnection) {
        connection.receiveMessage { [weak self] data, _, _, error in
            guard let self, error == nil, let data else { return }
            answer(data, on: connection)
            receive(on: connection)
        }
    }

    private func answer(_ data: Data, on connection: NWConnection) {
        guard let message = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
            let method = message["method"] as? String
        else { return }
        received.append((method, message["params"] as? [String: Any] ?? [:]))
        guard let id = message["id"], !silent.contains(method) else { return }
        let signedIn = installation.loadAuth() != nil
        let result: Any =
            method == "account/read"
            ? ["account": signedIn ? ["type": "chatgpt"] : NSNull(), "requiresOpenaiAuth": true]
            : [String: Any]()
        let reply = try! JSONSerialization.data(withJSONObject: ["id": id, "result": result])
        let text = NWProtocolWebSocket.Metadata(opcode: .text)
        connection.send(
            content: reply,
            contentContext: .init(identifier: "reply", metadata: [text]),
            completion: .idempotent)
    }
}

@Suite("AppServerClient")
struct AppServerClientTests {
    @Test("requests share one server")
    func sharesServer() async throws {
        let server = try await StandInServer()
        defer { server.tearDown() }
        try server.signIn(account: "a")
        let client = AppServerClient(installation: server.installation)
        async let first = client.request(method: "one", params: [:])
        async let second = client.request(method: "two", params: [:])
        _ = try await (first, second)
        #expect(server.count("initialize") == 1)
    }

    @Test("a server started while signed out is not kept: the next request sees the sign-in")
    func recoversFromSignedOut() async throws {
        let server = try await StandInServer()
        defer { server.tearDown() }
        let client = AppServerClient(installation: server.installation)
        do {
            try await client.request(method: "one", params: [:])
            Issue.record("expected the start to fail")
        } catch AppServerClient.ClientError.notAuthenticated {}

        try server.signIn(account: "a")
        try await client.request(method: "one", params: [:])
        #expect(server.count("one") == 1)
    }

    @Test("switching accounts starts a new server; a login file being rewritten doesn't")
    func accountSwitch() async throws {
        let server = try await StandInServer()
        defer { server.tearDown() }
        try server.signIn(account: "a")
        let client = AppServerClient(installation: server.installation)
        try await client.request(method: "one", params: [:])

        try Data().write(to: server.installation.authFileURL)
        try await client.request(method: "two", params: [:])
        #expect(server.count("initialize") == 1)

        try server.signIn(account: "b")
        try await client.request(method: "three", params: [:])
        #expect(server.count("initialize") == 2)
    }

    @Test("a lost connection fails open requests, tells subscribers, and is recovered from")
    func lostConnection() async throws {
        let server = try await StandInServer()
        defer { server.tearDown() }
        try server.signIn(account: "a")
        server.ignore("hang")
        let client = AppServerClient(installation: server.installation)
        var events = await client.events(of: []).makeAsyncIterator()

        let hanging = Task { try await client.request(method: "hang", params: [:]) }
        try await eventually { server.count("hang") == 1 }
        server.dropConnections()
        await #expect(throws: AppServerClient.ClientError.self) { try await hanging.value }
        guard case .connectionLost = await events.next() else {
            Issue.record("subscribers weren't told")
            return
        }

        try await client.request(method: "after", params: [:])
        #expect(server.count("after") == 1)
    }

    @Test("only refreshCredentials asks Codex to renew the login")
    func refresh() async throws {
        let server = try await StandInServer()
        defer { server.tearDown() }
        try server.signIn(account: "a")
        let client = AppServerClient(installation: server.installation)
        try await client.refreshCredentials()
        #expect(server.refreshes == [false, true])
    }
}
