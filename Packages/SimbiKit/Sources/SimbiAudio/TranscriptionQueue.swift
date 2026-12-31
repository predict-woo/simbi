import CodexKit
import Foundation
import SimbiKit

/// Why a note's transcription is standing still. The audio is safe on disk
/// in every case, and transcription continues by itself once it clears.
public enum TranscriptionHold: Equatable, Sendable {
    /// No usable ChatGPT sign-in, or ChatGPT turned it down.
    case signedOut
    /// ChatGPT can't be reached.
    case offline
    /// ChatGPT is answering with errors (rate limit, outage).
    case serverBusy
    /// transcript.vtt can't be written (disk full).
    case cannotSave
}

/// Where a note's transcription stands, for the UI and the jobs that need
/// the finished transcript.
public struct TranscriptionStatus: Equatable, Sendable {
    public var hold: TranscriptionHold?
    /// Every captured segment is in transcript.vtt.
    public var isComplete: Bool

    public init(hold: TranscriptionHold? = nil, isComplete: Bool = true) {
        self.hold = hold
        self.isComplete = isComplete
    }
}

/// How `TranscriptionQueue` paces retries; tests shorten the delays.
public struct TranscriptionRetryPolicy: Sendable {
    /// Delays between quick attempts at one segment; one more attempt than
    /// there are delays.
    public var backoff: [Duration]
    /// How long the queue rests before trying again while on hold.
    public var holdDelay: Duration
    /// Holds one segment may cause with server errors before it is given up
    /// on, so a segment the server chokes on can't block the ones behind it
    /// forever. Being offline, signed out or rate limited never counts.
    public var maxServerErrorHolds: Int

    public init(backoff: [Duration], holdDelay: Duration, maxServerErrorHolds: Int) {
        self.backoff = backoff
        self.holdDelay = holdDelay
        self.maxServerErrorHolds = maxServerErrorHolds
    }

    public static let standard = TranscriptionRetryPolicy(
        backoff: [.seconds(1), .seconds(4)], holdDelay: .seconds(30), maxServerErrorHolds: 10)
}

/// The pipeline actor a `TranscriptionQueue` belongs to.
protocol TranscriptionQueueOwner: Actor {
    func transcriptionQueue(did event: TranscriptionQueue.Event)
}

/// The path from a cut segment to its cue in `transcript.vtt`, shared by the
/// recording and import pipelines: `.simbi/pending/` on disk, bounded
/// parallel uploads, and the outbox that writes cues in timeline order.
///
/// A segment stays in `pending/` until its cue is in the transcript, so
/// quitting at any point loses nothing: `restorePending()` picks it up.
///
/// Not Sendable: owned by and confined to the pipeline actor, which the
/// methods that start uploads take as their `isolated` owner.
final class TranscriptionQueue {
    enum Event {
        /// A segment reached its final text (`inaudible` when given up on).
        case transcribed(cue: Int, text: String)
        /// The cue is in transcript.vtt.
        case written(cue: Int)
        case statusChanged(TranscriptionStatus)
    }

    /// The text of a cue whose transcription failed for good.
    static let inaudible = "[inaudible]"

    private let noteFolderURL: URL
    private let transcriber: Transcriber
    private let maxConcurrent: Int
    private let policy: TranscriptionRetryPolicy
    private let outbox: TranscriptOutbox

    /// Segments waiting for an upload slot, in cue order.
    private var waiting: [PendingSegment] = []
    private(set) var inFlight = 0
    private var hold: TranscriptionHold?
    private(set) var status = TranscriptionStatus()
    private var completionWaiters: [CheckedContinuation<Void, Never>] = []
    /// The rest between two tries while on hold.
    private var holdTimer: Task<Void, Never>?
    private var serverErrorHolds: [Int: Int] = [:]
    /// Cues given up on whose `[inaudible]` isn't written yet.
    private var abandoned: Set<Int> = []
    /// Cues queued by this process: `restorePending()` is for cues an
    /// earlier run left behind and must skip the live ones.
    private var tracked: Set<Int> = []
    private var retryingFailed = false
    /// Given-up segments the server turned down again in this run.
    private var hopeless: Set<Int> = []
    private var retired = false
    /// The transcript as copied into the fixer's worktree at pass start: the
    /// "before" side of the merge. In memory only, so a pass that dies with
    /// the app is simply dropped.
    private var fixerSnapshot: String?

    private var pendingDirURL: URL { NoteLayout.pendingDirURL(noteFolder: noteFolderURL) }
    private var failedDirURL: URL { NoteLayout.failedDirURL(noteFolder: noteFolderURL) }
    private var transcriptURL: URL { VTT.fileURL(noteFolder: noteFolderURL) }

    init(
        noteFolderURL: URL, transcriber: Transcriber, maxConcurrent: Int,
        policy: TranscriptionRetryPolicy
    ) {
        self.noteFolderURL = noteFolderURL
        self.transcriber = transcriber
        self.maxConcurrent = maxConcurrent
        self.policy = policy
        outbox = TranscriptOutbox(
            fileURL: VTT.fileURL(noteFolder: noteFolderURL),
            noteName: noteFolderURL.lastPathComponent)
    }

    /// Segments not yet uploading.
    var waitingCount: Int { waiting.count }

    // MARK: - Filling the queue

    /// Writes a segment's audio and sidecar to `pending/`. Every fallible
    /// step of queueing a segment is here, so a caller can commit its own
    /// bookkeeping between this and `enqueue`.
    func stage(_ segment: PendingSegment, pcm: [Float]) throws {
        try NoteLayout.createDirectory(pendingDirURL, inNote: noteFolderURL)
        let encoder = try OpusWebMEncoder(
            fileURL: PendingSegment.audioURL(cue: segment.cueIndex, in: pendingDirURL), mode: .create)
        try encoder.append(samples: pcm)
        try encoder.finish()
        try PersistedJSON.encoder().encode(segment)
            .write(to: PendingSegment.sidecarURL(cue: segment.cueIndex, in: pendingDirURL), options: .atomic)
    }

    /// Reserves a staged segment's place in the transcript and uploads it.
    func enqueue(_ segment: PendingSegment, owner: isolated some TranscriptionQueueOwner) {
        tracked.insert(segment.cueIndex)
        outbox.reserveCue(
            index: segment.cueIndex, start: segment.startSec, end: segment.endSec,
            speaker: SpeakerLabel.name(slot: segment.speaker),
            continuation: segment.continuation)
        waiting.append(segment)
        publishStatus(owner: owner)
        startUploads(owner: owner)
    }

    /// Queues a NOTE entry behind the cues already reserved.
    func append(_ entry: VTTEntry, owner: isolated some TranscriptionQueueOwner) {
        settle(outbox.append(entry), owner: owner)
    }

    /// Queues every segment an earlier run left in `pending/`, in cue order
    /// (smaller indices enter the outbox ahead of any new entries). Returns
    /// how many there were.
    func restorePending(owner: isolated some TranscriptionQueueOwner) -> Int {
        let leftover = PendingSegment.all(in: pendingDirURL)
            .filter { !tracked.contains($0.cueIndex) }
        guard !leftover.isEmpty else { return 0 }
        // The app can die between writing a cue and clearing its files.
        let written = cuesOnDisk()
        var count = 0
        for segment in leftover {
            switch written[segment.cueIndex] {
            case nil:
                enqueue(segment, owner: owner)
                count += 1
            case Self.inaudible:
                keepAsFailed(segment.cueIndex)
            default:
                PendingSegment.removeFiles(cue: segment.cueIndex, in: pendingDirURL)
            }
        }
        return count
    }

    /// The note's folder is about to move or go: stop touching files. What
    /// isn't written yet is in `pending/`, for the queue at the new path.
    func retire() {
        retired = true
        waiting = []
        holdTimer?.cancel()
        holdTimer = nil
        resumeCompletionWaiters()
    }

    // MARK: - Uploading

    private enum Outcome {
        case text(String)
        case hold(TranscriptionHold)
        case giveUp
    }

    private func startUploads(owner: isolated some TranscriptionQueueOwner) {
        // While on hold, one segment at a time tests the water.
        let slots = hold == nil ? maxConcurrent : 1
        while !retired, holdTimer == nil, inFlight < slots, !waiting.isEmpty {
            let segment = waiting.removeFirst()
            inFlight += 1
            Task { await self.upload(segment, owner: owner) }
        }
    }

    private func upload(
        _ segment: PendingSegment, owner: isolated some TranscriptionQueueOwner
    ) async {
        let cue = segment.cueIndex
        let outcome = await transcribe(cue, owner: owner)
        inFlight -= 1
        guard !retired else { return }
        switch outcome {
        case .text(let text):
            liftHold(owner: owner)
            finish(cue, text: text, owner: owner)
        case .giveUp:
            // Nothing is left whose upload could end the hold.
            if waiting.isEmpty, inFlight == 0 { liftHold(owner: owner) }
            abandoned.insert(cue)
            finish(cue, text: Self.inaudible, owner: owner)
        case .hold(let reason):
            let index = waiting.firstIndex { $0.cueIndex > cue } ?? waiting.endIndex
            waiting.insert(segment, at: index)
            rest(reason, owner: owner)
        }
        startUploads(owner: owner)
    }

    /// One segment's quick attempts, and what to do when they run out.
    private func transcribe(
        _ cue: Int, owner: isolated some TranscriptionQueueOwner
    ) async -> Outcome {
        let audioURL = PendingSegment.audioURL(cue: cue, in: pendingDirURL)
        var serverErrors = false
        for attempt in 0...policy.backoff.count {
            do {
                return .text(try await transcriber.transcribe(webmFile: audioURL))
            } catch {
                guard !retired else { return .giveUp }
                Log.recording.warning(
                    "transcribing cue \(cue) failed (attempt \(attempt + 1)): \(error)")
                switch error as? TranscriptionClient.TranscriptionError {
                case .authUnavailable, .authRejected: return .hold(.signedOut)
                case .unreachable: return .hold(.offline)
                case .rateLimited: return .hold(.serverBusy)
                case .serverError: serverErrors = true
                case .requestFailed, .malformedResponse, nil: serverErrors = false
                }
            }
            if attempt < policy.backoff.count {
                try? await Task.sleep(for: policy.backoff[attempt])
            }
        }
        if serverErrors {
            serverErrorHolds[cue, default: 0] += 1
            if serverErrorHolds[cue, default: 0] <= policy.maxServerErrorHolds {
                return .hold(.serverBusy)
            }
        }
        Log.recording.error("giving up on cue \(cue); keeping its audio in failed/")
        return .giveUp
    }

    private func finish(
        _ cue: Int, text: String, owner: isolated some TranscriptionQueueOwner
    ) {
        serverErrorHolds[cue] = nil
        owner.transcriptionQueue(did: .transcribed(cue: cue, text: text))
        settle(outbox.fulfillCue(index: cue, text: text), owner: owner)
    }

    /// Follows up on a write to the transcript: cues that made it in no
    /// longer need their audio, and a failed write is tried again later.
    private func settle(_ written: [Int], owner: isolated some TranscriptionQueueOwner) {
        for cue in written {
            if abandoned.remove(cue) != nil {
                keepAsFailed(cue)
            } else {
                PendingSegment.removeFiles(cue: cue, in: pendingDirURL)
            }
            owner.transcriptionQueue(did: .written(cue: cue))
        }
        if let error = outbox.writeError {
            Log.recording.error("writing transcript.vtt failed: \(error)")
            rest(.cannotSave, owner: owner)
        }
        publishStatus(owner: owner)
    }

    private func publishStatus(owner: isolated some TranscriptionQueueOwner) {
        let current = TranscriptionStatus(hold: hold, isComplete: outbox.isDrained)
        guard current != status else { return }
        status = current
        owner.transcriptionQueue(did: .statusChanged(current))
        if current.isComplete { resumeCompletionWaiters() }
    }

    /// Returns once everything queued is in the transcript, however long a
    /// hold lasts (or when the queue is retired).
    func waitUntilComplete(owner: isolated some TranscriptionQueueOwner) async {
        guard !status.isComplete, !retired else { return }
        await withCheckedContinuation { completionWaiters.append($0) }
    }

    private func resumeCompletionWaiters() {
        for waiter in completionWaiters { waiter.resume() }
        completionWaiters = []
    }

    /// Goes on hold for `reason` and tries again after a pause.
    private func rest(
        _ reason: TranscriptionHold, owner: isolated some TranscriptionQueueOwner
    ) {
        if hold != reason {
            Log.recording.warning(
                "transcription on hold (\(reason)); \(waiting.count) cues waiting")
            hold = reason
            publishStatus(owner: owner)
        }
        guard holdTimer == nil else { return }
        holdTimer = Task {
            try? await Task.sleep(for: self.policy.holdDelay)
            guard !Task.isCancelled else { return }
            self.holdTimer = nil
            if self.hold == .cannotSave {
                self.liftHold(owner: owner)
                self.settle(self.outbox.flush(), owner: owner)
            }
            self.startUploads(owner: owner)
        }
    }

    private func liftHold(owner: isolated some TranscriptionQueueOwner) {
        guard hold != nil else { return }
        Log.recording.info("transcription continues")
        hold = nil
        holdTimer?.cancel()
        holdTimer = nil
        publishStatus(owner: owner)
    }

    // MARK: - Second chances

    /// Tries segments that were given up on once more, one at a time, and
    /// puts the text where the transcript says `[inaudible]`. Leaves cues
    /// alone that someone has since filled in by hand.
    func retryFailed(owner: isolated some TranscriptionQueueOwner) async {
        guard !retryingFailed else { return }
        retryingFailed = true
        defer { retryingFailed = false }
        for segment in PendingSegment.all(in: failedDirURL) {
            let cue = segment.cueIndex
            guard !retired, !hopeless.contains(cue), cuesOnDisk()[cue] == Self.inaudible
            else { continue }
            do {
                let text = try await transcriber.transcribe(
                    webmFile: PendingSegment.audioURL(cue: cue, in: failedDirURL))
                guard !retired else { return }
                try outbox.applyEdits([
                    .init(index: cue, text: .init(from: Self.inaudible, to: text))
                ])
                PendingSegment.removeFiles(cue: cue, in: failedDirURL)
                Log.recording.info("recovered the text of cue \(cue)")
            } catch {
                Log.recording.warning("retrying failed cue \(cue) failed: \(error)")
                switch error as? TranscriptionClient.TranscriptionError {
                // Everything else in line would fail the same way.
                case .authUnavailable, .authRejected, .unreachable, .rateLimited: return
                case .serverError, .requestFailed, .malformedResponse, nil: hopeless.insert(cue)
                }
            }
        }
    }

    // MARK: - Other edits

    /// Renames a speaker throughout the transcript, between appends.
    func renameSpeaker(from: String, to: String) throws {
        try SpeakerRename.renameInFile(noteFolder: noteFolderURL, from: from, to: to)
    }

    /// Copies the transcript into the fixer's worktree. The fixer edits the
    /// copy (its only writable root), so the live file keeps one writer.
    func beginFixerPass() {
        let worktree = NoteLayout.fixerWorktreeURL(noteFolder: noteFolderURL)
        let live =
            (try? String(contentsOf: transcriptURL, encoding: .utf8))
            ?? VTT.header(noteName: noteFolderURL.lastPathComponent)
        fixerSnapshot = live
        do {
            try NoteLayout.createDirectory(worktree, inNote: noteFolderURL)
            try live.write(
                to: worktree.appending(path: VTT.fileName), atomically: true, encoding: .utf8)
        } catch {
            Log.recording.error("copying transcript into fixer worktree failed: \(error)")
        }
    }

    /// Replays the cues the fixer changed onto the live transcript, between
    /// appends. Returns how many were merged.
    func endFixerPass() -> Int {
        guard let before = fixerSnapshot else { return 0 }
        fixerSnapshot = nil
        let copyURL = NoteLayout.fixerWorktreeURL(noteFolder: noteFolderURL)
            .appending(path: VTT.fileName)
        guard let after = try? String(contentsOf: copyURL, encoding: .utf8) else {
            Log.recording.warning("fixer worktree transcript unreadable; merge skipped")
            return 0
        }
        let edits = TranscriptOutbox.fixerEdits(before: before, after: after)
        do {
            try outbox.applyEdits(edits)
            return edits.count
        } catch {
            Log.recording.error("applying \(edits.count) fixer edits failed: \(error)")
            return 0
        }
    }

    // MARK: - Files

    private func cuesOnDisk() -> [Int: String] {
        guard let text = try? String(contentsOf: transcriptURL, encoding: .utf8),
            let document = try? VTTParser.parse(text)
        else { return [:] }
        var cues: [Int: String] = [:]
        for case .cue(let index, _, _, _, let text, _) in document.entries {
            cues[index] = text
        }
        return cues
    }

    /// Moves a segment to `failed/`. The sidecar goes last, so a move that
    /// was interrupted is finished by the next `restorePending()`.
    private func keepAsFailed(_ cue: Int) {
        do {
            try NoteLayout.createDirectory(failedDirURL, inNote: noteFolderURL)
            for file in [PendingSegment.audioURL, PendingSegment.sidecarURL]
            where FileManager.default.fileExists(atPath: file(cue, pendingDirURL).path) {
                try FileManager.default.moveItem(
                    at: file(cue, pendingDirURL), to: file(cue, failedDirURL))
            }
        } catch {
            Log.recording.error("moving cue \(cue) segment to failed/ failed: \(error)")
        }
    }
}
