import Foundation
import SimbiKit

/// Failures shared by the one-shot Codex worker actors (file converter,
/// summarizer, titler). Public because callers (SimbiUI) pattern-match
/// `reportedFailure` for logging.
public enum CodexWorkerError: Error {
    case timeout
    case malformedResponse
    /// The turn stopped short: usage limit, network, or the server quit.
    case turnFailed(String)
    /// The turn ended without the output the worker's contract requires
    /// (no file written, no usable reply).
    case noOutput
    /// The thread replied "FAILED: <reason>"; carries the trimmed first
    /// line of that reply.
    case reportedFailure(String)
}

/// Wire shapes shared by every worker turn (verified in
/// Sources/simbi-appserver-spike/README.md).
enum CodexTurn {
    /// A single text input item for `turn/start`.
    static func textInput(_ text: String) -> [[String: any Sendable]] {
        [["type": "text", "text": text, "text_elements": [String]()]]
    }

    /// Workspace-write sandbox scoped to one root.
    static func workspaceWritePolicy(writableRoot: URL) -> [String: any Sendable] {
        [
            "type": "workspaceWrite",
            "writableRoots": [writableRoot.path],
            "networkAccess": false,
            "excludeTmpdirEnvVar": false,
            "excludeSlashTmp": false,
        ]
    }

    /// The `turn/start` params every Simbi turn shares: never-approve, a
    /// text input, an optional workspace-write scope, and the caller's
    /// model/effort overrides. Used by the fixer and the one-shot workers.
    static func startParams(
        threadId: String, text: String, writableRoot: URL?, model: String?, effort: String?
    ) -> [String: any Sendable] {
        var params: [String: any Sendable] = [
            "threadId": threadId,
            "input": textInput(text),
            "approvalPolicy": "never",
        ]
        if let writableRoot {
            params["sandboxPolicy"] = workspaceWritePolicy(writableRoot: writableRoot)
        }
        TurnOverrides.apply(model: model, effort: effort, to: &params)
        return params
    }

    /// Parses a `thread/start` result into the new thread's id.
    static func threadId(fromStartResult resultData: Data) throws -> String {
        let result = (try? JSONSerialization.jsonObject(with: resultData)) as? [String: Any]
        guard let thread = result?["thread"] as? [String: Any],
            let id = thread["id"] as? String
        else { throw CodexWorkerError.malformedResponse }
        return id
    }

    /// The new turn's id out of a `turn/start` result.
    static func turnId(fromStartResult resultData: Data) -> String? {
        let result = (try? JSONSerialization.jsonObject(with: resultData)) as? [String: Any]
        return (result?["turn"] as? [String: Any])?["id"] as? String
    }

    /// `thread/start` + `thread/name/set` in one step — naming forces
    /// rollout persistence (M1 spike gotcha #2), so no Simbi thread ever
    /// starts unnamed.
    static func startThread(
        client: any CodexServer, cwd: URL, sandbox: String, name: String
    ) async throws -> String {
        let resultData = try await client.request(
            method: "thread/start",
            params: ["cwd": cwd.path, "approvalPolicy": "never", "sandbox": sandbox])
        let id = try threadId(fromStartResult: resultData)
        _ = try await client.request(
            method: "thread/name/set", params: ["threadId": id, "name": name])
        return id
    }
}

/// The worker contract's output check — the promised file exists and is
/// non-empty. Shared by the converter, the summarizer, and the UI's
/// grading of externally-driven converter turns.
public enum WorkerOutput {
    public static func exists(at url: URL) -> Bool {
        ((try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int) ?? 0) > 0
    }
}

/// The lifecycle shared by the one-shot worker actors: start one thread,
/// name it (naming forces rollout persistence — M1 spike gotcha #2), run
/// one turn, await its completion, collect the final agent message, and
/// archive the thread on the way out. Each worker keeps only its own
/// inputs (instructions, sandbox shape) and its own reading of the result.
///
/// Runs may overlap (the converter dispatches one per imported file); all
/// bookkeeping is per-thread.
actor CodexWorkerTurnRunner {
    struct Spec: Sendable {
        var cwd: URL
        /// `thread/start` sandbox ("workspace-write" / "read-only").
        var sandbox: String
        /// Turn sandbox scope; nil inherits the thread's sandbox (titler).
        var writableRoot: URL?
        var model: String?
        var effort: String?
        var turnTimeout: Duration
        /// Consulted when the run ends: false leaves the thread unarchived
        /// (a viewer window holds it open — its close handler archives
        /// instead).
        var shouldArchiveOnEnd: @Sendable (String) async -> Bool = { _ in true }
    }

    /// A run in flight. Its thread's events can arrive before the run gets
    /// around to waiting for them, so the outcome is kept until it does.
    private struct Run {
        /// The last agent message; at the end of the turn it is the
        /// worker's reply.
        var message: String?
        var outcome: Result<Void, any Error>?
        var waiter: CheckedContinuation<Void, any Error>?
    }

    private let client: any CodexServer
    private let spec: Spec
    /// By thread. The server reports every thread's events (the fixer's,
    /// viewer terminals'), so anything not in here is ignored.
    private var runs: [String: Run] = [:]
    private var listener: Task<Void, Never>?

    init(client: any CodexServer, spec: Spec) {
        self.client = client
        self.spec = spec
    }

    deinit { listener?.cancel() }

    /// `item/completed` → (threadId, text) when the item is the agent's
    /// message; nil for every other item type or shape.
    nonisolated static func agentMessage(
        fromItemCompleted paramsData: Data
    ) -> (threadId: String, text: String)? {
        let params = (try? JSONSerialization.jsonObject(with: paramsData)) as? [String: Any]
        guard let threadId = params?["threadId"] as? String,
            let item = params?["item"] as? [String: Any],
            item["type"] as? String == "agentMessage",
            let text = item["text"] as? String
        else { return nil }
        return (threadId, text)
    }

    /// The trimmed first line of the reply when it starts with "FAILED"
    /// (case-insensitive) — the instruction contract's failure shape —
    /// nil otherwise.
    nonisolated static func reportedFailure(in message: String) -> String? {
        let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.lowercased().hasPrefix("failed") else { return nil }
        return String(trimmed.prefix(while: { !$0.isNewline }))
            .trimmingCharacters(in: .whitespaces)
    }

    /// Runs one thread+turn end-to-end and returns the final agent message
    /// (nil when the turn produced none). `onThreadStarted` fires as soon
    /// as the thread id is known so the caller can persist it
    /// (state.json records thread ids).
    func run(
        instructions: String,
        threadName: String,
        onThreadStarted: @Sendable (String) async -> Void = { _ in }
    ) async throws -> String? {
        await listen()

        let threadId = try await CodexTurn.startThread(
            client: client, cwd: spec.cwd, sandbox: spec.sandbox, name: threadName)
        runs[threadId] = Run()
        await onThreadStarted(threadId)

        defer {
            runs[threadId] = nil
            // Archived when the run ends — success or failure — unless a
            // viewer window holds the thread open.
            Task { [client, shouldArchive = spec.shouldArchiveOnEnd] in
                guard await shouldArchive(threadId) else { return }
                do {
                    _ = try await client.request(
                        method: "thread/archive", params: ["threadId": threadId])
                } catch {
                    Log.codex.warning("archiving worker thread \(threadId) failed: \(error)")
                }
            }
        }

        _ = try await client.request(
            method: "turn/start",
            params: CodexTurn.startParams(
                threadId: threadId, text: instructions, writableRoot: spec.writableRoot,
                model: spec.model, effort: spec.effort))
        try await awaitTurnEnd(threadId: threadId)
        return runs[threadId]?.message
    }

    private func listen() async {
        guard listener == nil else { return }
        let events = await client.events(of: ["item/completed", CodexTurnEnd.method])
        listener = Task { [weak self] in
            for await event in events {
                guard let self else { return }
                await self.handle(event)
            }
        }
    }

    private func handle(_ event: CodexServerEvent) {
        switch event {
        case .notification(CodexTurnEnd.method, let params):
            guard let end = CodexTurnEnd(params: params) else { return }
            settle(
                end.threadId,
                end.failure.map { .failure(CodexWorkerError.turnFailed($0)) } ?? .success(()))
        case .notification(_, let params):
            guard let message = Self.agentMessage(fromItemCompleted: params) else { return }
            runs[message.threadId]?.message = message.text
        case .connectionLost:
            for threadId in runs.keys {
                settle(threadId, .failure(CodexWorkerError.turnFailed("the Codex server quit")))
            }
        }
    }

    /// Records how a run's turn ended; only the first outcome counts.
    private func settle(_ threadId: String, _ outcome: Result<Void, any Error>) {
        guard var run = runs[threadId], run.outcome == nil else { return }
        run.outcome = outcome
        let waiter = run.waiter
        run.waiter = nil
        runs[threadId] = run
        waiter?.resume(with: outcome)
    }

    private func awaitTurnEnd(threadId: String) async throws {
        if let outcome = runs[threadId]?.outcome { return try outcome.get() }
        let timeout = Task { [turnTimeout = spec.turnTimeout] in
            try? await Task.sleep(for: turnTimeout)
            guard !Task.isCancelled else { return }
            self.settle(threadId, .failure(CodexWorkerError.timeout))
        }
        defer { timeout.cancel() }
        try await withCheckedThrowingContinuation { runs[threadId]?.waiter = $0 }
    }
}
