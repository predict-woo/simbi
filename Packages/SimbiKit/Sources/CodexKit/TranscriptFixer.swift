import Foundation
import SimbiKit

/// Host hooks around each fixer pass. The pipeline implements these: it
/// refreshes the fixer's worktree copy of the transcript before a turn and
/// merges the per-cue diff back into the live file after — so the live
/// transcript.vtt keeps exactly ONE writer and fixer passes can never race
/// (or corrupt) the pipeline's appends.
public protocol TranscriptFixerHost: AnyObject, Sendable {
    func fixerWillStartPass() async
    /// Returns the number of cue edits merged into the live transcript.
    @discardableResult
    func fixerDidCompletePass() async -> Int
}

/// Coarse fixer activity for the UI (the header button's status):
/// one event per milestone, no payloads.
public enum FixerEvent: Equatable, Sendable {
    /// The note has a fixer thread, new or resumed.
    case threadReady
    /// A pass began.
    case passStarted
    /// A pass ended; any edits were merged into the live transcript.
    case passCompleted
    /// Recording stopped and nothing is left to do: every cue has been
    /// reviewed, or can't be (no Codex, a pass that failed).
    case done
}

/// The per-note transcript-fixer thread: a Codex worker
/// thread that fixes ASR errors in newly appended cues and unifies speaker
/// names. It works on a snapshot COPY of the transcript in
/// `.simbi/fixer-worktree/` (its cwd and sole writable root) with plain
/// apply_patch edits; the host diffs and merges each pass into the live
/// file (see `TranscriptFixerHost`).
///
/// Pass policy: a pass starts when ≥ 1 cue has been appended since the last
/// one AND the thread has no active turn, and covers everything new. Cues of
/// a failed pass are covered again by the next one. `finish()` runs the last.
///
/// Fixing is polish: no failure here ever reaches the recording.
public actor TranscriptFixer {
    /// Bumped whenever the thread's *contract* (worktree cwd, merge
    /// behavior, ping protocol) changes incompatibly. A note's saved
    /// thread carries the instructions it was created with, so threads
    /// from an older version are retired and recreated instead of
    /// resumed; the instruction *text* (user-editable FIXER.md) is
    /// tracked separately via its fingerprint. History: 1 =
    /// snapshot-and-replay worktree, 2 = per-cue speaker-attribution fixes.
    static let instructionsVersion = 2

    /// The turn in flight.
    private struct Pass {
        let id = UUID()
        /// The cues under review; nil for the turn that hands a new thread
        /// its instructions.
        let cues: ClosedRange<Int>?
        /// Known once the server has accepted the turn.
        var turnId: String?
        var timeout: Task<Void, Never>?
        /// Its edits are being merged.
        var ending = false
    }

    private let noteFolderURL: URL
    private let client: any CodexServer
    /// Model override for fixer turns; nil = thread default.
    private let model: String?
    /// Reasoning-effort override; nil = the model's own default.
    private let effort: String?
    /// The thread's opening instructions — FIXER.md's resolved text,
    /// injected by the caller; defaults to the built-in prompt.
    private let instructions: String
    /// Bound on one pass: a hung turn must not hold up the ones after it.
    private let passTimeout: Duration

    private var threadId: String?
    private var pass: Pass?
    private var newestCue = 0
    private var reviewedCue = 0
    private var finishing = false
    private var listener: Task<Void, Never>?
    /// Weak: the pipeline owns the fixer; the back-reference must not keep
    /// either alive.
    private weak var host: (any TranscriptFixerHost)?
    /// Coarse status events for the header button; nil = nobody watching.
    private var eventSink: (@Sendable (FixerEvent) -> Void)?

    private var worktreeURL: URL { NoteLayout.fixerWorktreeURL(noteFolder: noteFolderURL) }

    public init(
        noteFolderURL: URL, client: any CodexServer,
        model: String? = nil, effort: String? = nil,
        instructions: String = AgentInstructions.fixer.defaultContents,
        passTimeout: Duration = .seconds(900)
    ) {
        self.noteFolderURL = noteFolderURL
        self.client = client
        self.model = model
        self.effort = effort
        self.instructions = instructions
        self.passTimeout = passTimeout
    }

    deinit { listener?.cancel() }

    /// The pipeline registers itself as host before recording starts.
    public func setHost(_ host: any TranscriptFixerHost) {
        self.host = host
    }

    /// The UI registers a coarse activity feed before recording starts.
    public func setEventSink(_ sink: @escaping @Sendable (FixerEvent) -> Void) {
        self.eventSink = sink
    }

    // MARK: - Lifecycle

    /// Opens the note's fixer thread. Without Codex there is none, and the
    /// transcript simply stays as transcribed.
    public func start() async {
        do {
            // The thread's cwd; must exist before thread/start.
            try NoteLayout.createDirectory(worktreeURL, inNote: noteFolderURL)
            await listen()
            try await openThread()
        } catch {
            Log.codex.warning("fixer thread failed to start: \(error)")
            return
        }
        eventSink?(.threadReady)
        await startPassIfIdle()
    }

    /// Called when a cue lands in transcript.vtt.
    public func cueAppended(index: Int) async {
        newestCue = max(newestCue, index)
        await startPassIfIdle()
    }

    /// No more recording: reviews what is left, then reports `.done`.
    public func finish() async {
        finishing = true
        await startPassIfIdle()
        doneIfIdle()
    }

    /// Drops the pass in flight. The note folder is about to move, and a
    /// running turn would write to its old path.
    public func cancel() async {
        host = nil
        eventSink = nil
        listener?.cancel()
        let running = pass
        running?.timeout?.cancel()
        pass = nil
        guard let threadId else { return }
        self.threadId = nil
        guard let turnId = running?.turnId else { return }
        do {
            try await client.request(
                method: "turn/interrupt", params: ["threadId": threadId, "turnId": turnId])
        } catch {
            Log.codex.warning("stopping the fixer's turn failed: \(error)")
        }
    }

    // MARK: - Thread

    /// Resumes the note's saved thread, or starts one when there is none,
    /// its instructions are outdated, or Codex no longer has it.
    private func openThread() async throws {
        let fingerprint = AgentInstructions.fingerprint(instructions)
        let saved = NoteRecordingState.current(noteFolder: noteFolderURL)
        if let id = saved.fixerThreadId,
            saved.fixerInstructionsVersion == Self.instructionsVersion,
            saved.fixerInstructionsHash == fingerprint
        {
            do {
                try await resume(id)
                threadId = id
                return
            } catch {
                Log.codex.warning("resuming the fixer thread failed, starting a new one: \(error)")
            }
        }

        let id = try await CodexTurn.startThread(
            client: client, cwd: worktreeURL, sandbox: "workspace-write",
            name: "[simbi] fixer: \(noteFolderURL.lastPathComponent)")
        threadId = id
        do {
            try await startPass(text: instructions, cues: nil)
        } catch {
            // Without its instructions the thread is useless.
            threadId = nil
            throw error
        }
        try NoteRecordingState.update(noteFolder: noteFolderURL) { state in
            state.fixerThreadId = id
            state.fixerInstructionsVersion = Self.instructionsVersion
            state.fixerInstructionsHash = fingerprint
        }
    }

    private func resume(_ id: String) async throws {
        do {
            try await client.request(method: "thread/resume", params: ["threadId": id])
        } catch {
            // Designed fallback: an archived thread resumes only after unarchiving.
            Log.codex.info("thread/resume failed; unarchiving and retrying: \(error)")
            _ = try? await client.request(method: "thread/unarchive", params: ["threadId": id])
            try await client.request(method: "thread/resume", params: ["threadId": id])
        }
    }

    // MARK: - Passes

    private func startPassIfIdle() async {
        guard pass == nil, let threadId, newestCue > reviewedCue else { return }
        let cues = (reviewedCue + 1)...newestCue
        let text =
            cues.count == 1
            ? "Cue \(newestCue) is new — review and fix."
            : "Cues \(cues.lowerBound)..\(cues.upperBound) are new — review and fix."
        do {
            do {
                try await startPass(text: text, cues: cues)
            } catch {
                // A restarted server doesn't know the thread until it is resumed.
                try await resume(threadId)
                try await startPass(text: text, cues: cues)
            }
        } catch {
            Log.codex.error("fixer pass over cues \(cues) failed to start: \(error)")
        }
    }

    private func startPass(text: String, cues: ClosedRange<Int>?) async throws {
        guard let threadId else { return }
        // Claimed before the first suspension: a second pass would overwrite
        // the working copy under this one.
        var started = Pass(cues: cues)
        started.timeout = Task { [passTimeout, id = started.id] in
            try? await Task.sleep(for: passTimeout)
            guard !Task.isCancelled else { return }
            await self.passEnded(id, failure: "timed out")
        }
        pass = started
        // Refresh the working copy from the live file before the model
        // looks at it.
        await host?.fixerWillStartPass()
        eventSink?(.passStarted)
        do {
            // Workspace-write scoped to the fixer's worktree — the live
            // note folder (transcript.vtt included) is read-only to it.
            let response = try await client.request(
                method: "turn/start",
                params: CodexTurn.startParams(
                    threadId: threadId, text: text, writableRoot: worktreeURL,
                    model: model, effort: effort))
            if pass?.id == started.id { pass?.turnId = CodexTurn.turnId(fromStartResult: response) }
        } catch {
            if pass?.id == started.id {
                started.timeout?.cancel()
                pass = nil
                eventSink?(.passCompleted)
            }
            throw error
        }
    }

    private func passEnded(_ id: UUID, failure: String?) async {
        guard let ended = pass, ended.id == id, !ended.ending else { return }
        pass?.ending = true
        ended.timeout?.cancel()
        // Merge this pass's edits into the live file BEFORE the next pass
        // snapshots it — the next working copy must include them.
        await host?.fixerDidCompletePass()
        pass = nil
        eventSink?(.passCompleted)
        if let failure {
            // Not repeated right away: whatever stopped it (usage limit,
            // offline) would stop it again.
            Log.codex.warning("fixer pass failed: \(failure)")
        } else {
            reviewedCue = max(reviewedCue, ended.cues?.upperBound ?? 0)
            await startPassIfIdle()
        }
        doneIfIdle()
    }

    private func doneIfIdle() {
        guard finishing, pass == nil else { return }
        eventSink?(.done)
    }

    // MARK: - Server events

    private func listen() async {
        guard listener == nil else { return }
        let events = await client.events(of: [CodexTurnEnd.method])
        listener = Task { [weak self] in
            for await event in events {
                guard let self else { return }
                await self.handle(event)
            }
        }
    }

    private func handle(_ event: CodexServerEvent) async {
        guard let pass else { return }
        switch event {
        case .notification(_, let params):
            // Viewer terminals can run turns of their own on the thread.
            guard let end = CodexTurnEnd(params: params), end.threadId == threadId,
                pass.turnId == nil || end.turnId == nil || end.turnId == pass.turnId
            else { return }
            await passEnded(pass.id, failure: end.failure)
        case .connectionLost:
            await passEnded(pass.id, failure: "the Codex server quit")
        }
    }
}
