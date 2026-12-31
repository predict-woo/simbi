import Foundation
import Testing

@testable import CodexKit

@Suite("Codex worker turns")
struct CodexWorkerTurnRunnerTests {
    private func runner(
        _ server: FakeCodexServer, timeout: Duration = .seconds(30)
    ) -> CodexWorkerTurnRunner {
        CodexWorkerTurnRunner(
            client: server,
            spec: .init(
                cwd: FileManager.default.temporaryDirectory, sandbox: "read-only",
                writableRoot: nil, turnTimeout: timeout))
    }

    @Test("returns the last agent message, also when the turn ends right away")
    func returnsReply() async throws {
        let server = FakeCodexServer()
        await server.endNextTurnAtOnce(reply: "Weekly Sync")
        let reply = try await runner(server).run(instructions: "name it", threadName: "t")
        #expect(reply == "Weekly Sync")
        try await eventually { await server.requests("thread/archive").count == 1 }
    }

    @Test("a turn that fails is reported at once, with Codex's reason")
    func failedTurn() async throws {
        let server = FakeCodexServer()
        await server.endNextTurnAtOnce(status: "failed", error: "usage limit reached")
        do {
            _ = try await runner(server).run(instructions: "go", threadName: "t")
            Issue.record("expected the run to fail")
        } catch CodexWorkerError.turnFailed(let reason) {
            #expect(reason == "usage limit reached")
        }
    }

    @Test("a run ends when the server goes away instead of waiting for its timeout")
    func lostConnection() async throws {
        let server = FakeCodexServer()
        let run = Task { try await runner(server).run(instructions: "go", threadName: "t") }
        try await eventually { await server.requests("turn/start").count == 1 }
        await server.loseConnection()
        await #expect(throws: CodexWorkerError.self) { try await run.value }
    }

    @Test("a hung turn times out")
    func timeout() async throws {
        let server = FakeCodexServer()
        do {
            _ = try await runner(server, timeout: .milliseconds(50))
                .run(instructions: "go", threadName: "t")
            Issue.record("expected a timeout")
        } catch CodexWorkerError.timeout {}
    }
}
