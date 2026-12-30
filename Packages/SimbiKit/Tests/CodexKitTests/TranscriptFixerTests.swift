import Foundation
import SimbiKit
import Testing

@testable import CodexKit

@Suite("TranscriptFixer")
struct TranscriptFixerTests {
    private final class EventLog: @unchecked Sendable {
        private let lock = NSLock()
        private var events: [FixerEvent] = []
        func add(_ event: FixerEvent) { lock.withLock { events.append(event) } }
        var all: [FixerEvent] { lock.withLock { events } }
        func count(_ event: FixerEvent) -> Int { all.count { $0 == event } }
    }

    private struct Fixture {
        let note: URL
        let server = FakeCodexServer()
        let log = EventLog()
        let fixer: TranscriptFixer

        init(timeout: Duration = .seconds(30)) async throws {
            note = FileManager.default.temporaryDirectory
                .appending(path: "simbi-fixer-\(UUID().uuidString)", directoryHint: .isDirectory)
            try FileManager.default.createDirectory(at: note, withIntermediateDirectories: true)
            fixer = TranscriptFixer(
                noteFolderURL: note, client: server, instructions: "fix it", passTimeout: timeout)
            await fixer.setEventSink { [log] in log.add($0) }
        }

        func tearDown() { try? FileManager.default.removeItem(at: note) }

        var passes: [String] {
            get async { await server.requests("turn/start").compactMap(\.text) }
        }

        /// Starts the thread and lets it read its instructions.
        func start() async throws {
            await server.endNextTurnAtOnce()
            await fixer.start()
            try await eventually { log.count(.passCompleted) == 1 }
        }
    }

    @Test("a new thread gets its instructions and is remembered; the next recording resumes it")
    func threadIdentity() async throws {
        let first = try await Fixture()
        defer { first.tearDown() }
        try await first.start()
        #expect(await first.passes == ["fix it"])
        #expect(NoteRecordingState.current(noteFolder: first.note).fixerThreadId == "thread-1")

        let again = TranscriptFixer(
            noteFolderURL: first.note, client: first.server, instructions: "fix it")
        await again.start()
        #expect(await first.server.requests("thread/start").count == 1)
        #expect(await first.server.requests("thread/resume").map(\.threadId) == ["thread-1"])

        // Edited instructions need a thread that has read them.
        let edited = TranscriptFixer(
            noteFolderURL: first.note, client: first.server, instructions: "fix it well")
        await edited.start()
        #expect(await first.server.requests("thread/start").count == 2)
        #expect(NoteRecordingState.current(noteFolder: first.note).fixerThreadId == "thread-2")
    }

    @Test("a thread Codex no longer has is replaced by a new one")
    func lostThread() async throws {
        let fixture = try await Fixture()
        defer { fixture.tearDown() }
        try NoteRecordingState(
            fixerThreadId: "gone",
            fixerInstructionsVersion: TranscriptFixer.instructionsVersion,
            fixerInstructionsHash: AgentInstructions.fingerprint("fix it")
        ).save(noteFolder: fixture.note)
        await fixture.server.refuse("thread/resume", count: 2)
        await fixture.fixer.start()
        #expect(NoteRecordingState.current(noteFolder: fixture.note).fixerThreadId == "thread-1")
        #expect(fixture.log.count(.threadReady) == 1)
    }

    @Test("cues of a failed pass are reviewed again by the next one")
    func failedPassIsCoveredAgain() async throws {
        let fixture = try await Fixture()
        defer { fixture.tearDown() }
        try await fixture.start()

        await fixture.server.endNextTurnAtOnce(status: "failed", error: "usage limit")
        await fixture.fixer.cueAppended(index: 1)
        try await eventually { fixture.log.count(.passCompleted) == 2 }

        await fixture.fixer.cueAppended(index: 2)
        #expect(await fixture.passes.last == "Cues 1..2 are new — review and fix.")
    }

    @Test("a pass ends when the server goes away, and the next one resumes the thread")
    func lostConnection() async throws {
        let fixture = try await Fixture()
        defer { fixture.tearDown() }
        try await fixture.start()

        await fixture.fixer.cueAppended(index: 1)
        await fixture.server.loseConnection()
        try await eventually { fixture.log.count(.passCompleted) == 2 }

        // The restarted server doesn't know the thread yet.
        await fixture.server.refuse("turn/start")
        await fixture.fixer.cueAppended(index: 2)
        #expect(await fixture.server.requests("thread/resume").count == 1)
        #expect(await fixture.passes.last == "Cues 1..2 are new — review and fix.")
    }

    @Test("a hung pass times out")
    func passTimeout() async throws {
        let fixture = try await Fixture(timeout: .milliseconds(50))
        defer { fixture.tearDown() }
        await fixture.fixer.start()
        try await eventually { fixture.log.count(.passCompleted) == 1 }
    }

    @Test("done comes after the last pass")
    func doneAfterLastPass() async throws {
        let fixture = try await Fixture()
        defer { fixture.tearDown() }
        try await fixture.start()
        await fixture.fixer.cueAppended(index: 1)
        await fixture.fixer.finish()
        #expect(fixture.log.count(.done) == 0)
        await fixture.server.endTurn()
        try await eventually { fixture.log.all.last == .done }
    }

    @Test("done also comes when Codex was never there")
    func doneWithoutCodex() async throws {
        let fixture = try await Fixture()
        defer { fixture.tearDown() }
        await fixture.server.refuse("thread/start")
        await fixture.fixer.start()
        await fixture.fixer.cueAppended(index: 1)
        await fixture.fixer.finish()
        #expect(fixture.log.all == [.done])
    }

    @Test("cancelling stops the running turn and says nothing more")
    func cancel() async throws {
        let fixture = try await Fixture()
        defer { fixture.tearDown() }
        try await fixture.start()
        await fixture.fixer.cueAppended(index: 1)
        let before = fixture.log.all.count
        await fixture.fixer.cancel()
        #expect(await fixture.server.requests("turn/interrupt").map(\.turnId) == ["turn-2"])
        await fixture.server.endTurn(status: "interrupted")
        await fixture.fixer.cueAppended(index: 2)
        #expect(await fixture.passes.count == 2)
        #expect(fixture.log.all.count == before)
    }
}
