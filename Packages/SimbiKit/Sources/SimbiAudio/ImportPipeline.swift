import CodexKit
import Foundation
import SimbiKit

/// The media-import pipeline actor: decodes one
/// `files/` media file into the note's `audio.webm` as a new session,
/// analyzes it offline (VAD + Sortformer), builds speaker-attributed
/// blocks, then transcribes them through the same queue as the live
/// pipeline. Crash-safe via a two-phase `state.json` marker: phase 1
/// (writing the audio and every segment to upload) rolls back on failure,
/// phase 2 (transcribing) has everything on disk and resumes from there.
public actor ImportPipeline {
    public struct Progress: Equatable, Sendable {
        public enum Stage: Equatable, Sendable {
            /// Decoding into audio.webm — the timeline is still growing,
            /// so playback stays hidden until this stage ends.
            case analyzing(seconds: TimeInterval)
            /// Audio is final; the offline models are labeling speakers.
            case diarizing
            /// `hold` says why nothing is moving, if so.
            case transcribing(done: Int, total: Int, hold: TranscriptionHold?)
            /// One end-of-import fixer pass over the whole transcript.
            case fixing
            case finished
            case failed(String)
        }
        public let fileName: String
        public let stage: Stage
    }

    private let noteFolderURL: URL
    private let decoder: any MediaDecoding
    private let analyzer: any OfflineAnalyzing
    private let transcription: TranscriptionQueue
    private var running = false
    private var progressContinuation: AsyncStream<Progress>.Continuation?
    /// Optional end-of-import fixer: one pass
    /// over the whole imported transcript after the upload drain; failures
    /// never affect the import (degraded mode: fixing just doesn't happen).
    private var fixer: TranscriptFixer?
    /// Highest cue index this import wrote; the fixer pass covers 1..N.
    private var lastImportedCue = 0
    private var transcribed = 0
    private var toTranscribe = 0
    private var activeFileName = ""

    private var audioFileURL: URL { NoteLayout.audioURL(noteFolder: noteFolderURL) }

    private static func seconds(_ samples: Int) -> TimeInterval {
        TimeInterval(samples) / TimeInterval(CutConstants.sampleRate)
    }

    public init(
        noteFolderURL: URL, transcriber: Transcriber,
        decoder: any MediaDecoding, analyzer: any OfflineAnalyzing,
        retryPolicy: TranscriptionRetryPolicy = .standard
    ) {
        self.noteFolderURL = noteFolderURL
        self.decoder = decoder
        self.analyzer = analyzer
        self.transcription = TranscriptionQueue(
            noteFolderURL: noteFolderURL, transcriber: transcriber,
            maxConcurrent: ImportConstants.uploadMaxConcurrent, policy: retryPolicy)
    }

    /// Re-subscribing finishes the previous stream so an old consumer's
    /// `for await` ends instead of suspending forever (same contract as
    /// `RecordingPipeline.liveUpdates`).
    public func progressUpdates() -> AsyncStream<Progress> {
        progressContinuation?.finish()
        return AsyncStream { continuation in
            self.progressContinuation = continuation
        }
    }

    private func emit(_ fileName: String, _ stage: Progress.Stage) {
        progressContinuation?.yield(Progress(fileName: fileName, stage: stage))
    }

    /// Attaches the note's fixer before `run()` (nil = fixing disabled).
    public func attachFixer(_ fixer: TranscriptFixer?) async {
        self.fixer = fixer
        await fixer?.setHost(self)
    }

    // MARK: - End-of-import fixer pass

    /// One coalesced pass over cues 1..lastImportedCue on the note's fixer
    /// thread. Never fails the import, which is complete and correct by now:
    /// the fixer reports done whatever happens to it.
    private func runFixerPass(fileName: String) async {
        guard let fixer, lastImportedCue > 0 else { return }
        emit(fileName, .fixing)
        let (done, signal) = AsyncStream.makeStream(of: Void.self)
        await fixer.setEventSink { event in
            if event == .done { signal.finish() }
        }
        await fixer.start()
        await fixer.cueAppended(index: lastImportedCue)
        await fixer.finish()
        for await _ in done {}
    }

    /// Renames a speaker throughout the transcript.
    public func renameSpeaker(from: String, to: String) throws {
        try transcription.renameSpeaker(from: from, to: to)
    }

    /// Full import of the media file at `fileURL` — read in place from
    /// wherever the user's file lives; nothing is copied into the note
    /// folder (the decoded `audio.webm` IS the recording). Throws on
    /// failure after rollback.
    public func run(fileURL: URL) async throws {
        guard !running else { throw ImportPipelineError.importAlreadyRunning }
        let fileName = fileURL.lastPathComponent
        running = true
        lastImportedCue = 0
        defer { running = false }
        do {
            // Pre-flight, under the state lock, before the marker or any
            // file is touched: a crashed live session must be recovered
            // first (audio.webm holds its real audio past totalSamples, so
            // a rollback here would truncate it), and a leftover phase-2
            // marker must drain via resumePhase2 first (overwriting it with
            // a fresh phase-1 marker would orphan its pending sidecars).
            var preflight: ImportPipelineError?
            try NoteRecordingState.update(noteFolder: noteFolderURL) { state in
                if state.activeSession != nil {
                    preflight = .recordingRecoveryPending
                } else if state.activeImport?.phase == 2 {
                    preflight = .resumePending
                }
            }
            if let preflight { throw preflight }
            try await analyzer.prepare()
            var base = 0
            var session = 0
            try NoteRecordingState.update(noteFolder: noteFolderURL) { state in
                base = state.totalSamples
                session = state.sessionCount + 1
                state.activeImport = .init(
                    fileName: fileName, n: session, baseSamples: base, phase: 1)
                state.imports[fileName] = .init(status: .analyzing)
            }
            let phase1 = try await runPhase1(fileURL: fileURL, fileName: fileName, base: base)
            try NoteRecordingState.update(noteFolder: noteFolderURL) { state in
                state.totalSamples = base + phase1.samples
                state.sessionCount = session
                state.lastSessionEnd = .now
                state.nextCueIndex += phase1.segmentCount
                state.activeImport?.phase = 2
                state.imports[fileName]?.status = .transcribing
            }
            await runPhase2(
                fileName: fileName, timeline: phase1.timeline, session: session,
                offset: Self.seconds(base), end: Self.seconds(base + phase1.samples))
            // One fixer pass over the whole imported transcript, after
            // every cue is terminal and before the import reports done.
            // Failures degrade to "no fixing" — never a failed import.
            await runFixerPass(fileName: fileName)
            try NoteRecordingState.update(noteFolder: noteFolderURL) { state in
                state.activeImport = nil
                state.imports[fileName]?.status = .done
            }
            emit(fileName, .finished)
        } catch {
            // Phase-1 failure: undo the audio append and the marker (the
            // rollback both no-op once the marker says phase 2 — committed
            // audio must survive, and a leftover phase-2 marker is exactly
            // what tells the next note open to resume draining pending
            // uploads via resumePhase2 — and no-op again when nothing was
            // written yet: pre-flight refusals and prepare failures happen
            // before the marker exists).
            try? Self.rollbackStalePhase1(noteFolder: noteFolderURL)
            try? NoteRecordingState.update(noteFolder: noteFolderURL) { state in
                state.imports[fileName] = .init(status: .failed)
            }
            emit(fileName, .failed("\(error)"))
            throw error
        }
    }

    /// What phase 1 leaves for phase 2: the segments are on disk, so the
    /// decoded audio (hundreds of MB per hour) is not needed any more.
    private struct Phase1 {
        enum Entry {
            case gap(start: TimeInterval, end: TimeInterval)
            case segment(PendingSegment)
        }
        let samples: Int
        let timeline: [Entry]
        var segmentCount: Int {
            timeline.count { if case .segment = $0 { true } else { false } }
        }
    }

    /// Decode → append-encode → analyze → build blocks → encode each into
    /// `.simbi/pending/`. Nothing touches the transcript in phase 1.
    private func runPhase1(
        fileURL: URL, fileName: String, base: Int
    ) async throws -> Phase1 {
        let (encoder, _) = try OpusWebMEncoder.forNextSession(
            fileURL: audioFileURL, baseSamples: base)
        // Only past this point may bytes land in audio.webm; before the
        // flag flips (e.g. the bookkeeping probe threw), rollback must not
        // touch the file — its contents are not this import's to undo.
        try NoteRecordingState.update(noteFolder: noteFolderURL) { state in
            state.activeImport?.audioTouched = true
        }
        var pcm: [Float] = []
        for try await batch in decoder.decode(url: fileURL) {
            pcm.append(contentsOf: batch)
            try encoder.append(samples: batch)
            try encoder.flush()
            emit(fileName, .analyzing(seconds: Self.seconds(pcm.count)))
        }
        guard !pcm.isEmpty else { throw ImportPipelineError.noAudio }
        try encoder.finish()
        // Audio is final from here — the UI may offer playback now.
        emit(fileName, .diarizing)
        let records = try await analyzer.analyze(pcm)
        return Phase1(
            samples: pcm.count,
            timeline: try stageSegments(
                ImportBlockBuilder.build(records: records), pcm: pcm, base: base))
    }

    private func stageSegments(
        _ entries: [ImportTimelineEntry], pcm: [Float], base: Int
    ) throws -> [Phase1.Entry] {
        let end = Self.seconds(base + pcm.count)
        func noteTime(_ frame: Int) -> TimeInterval {
            min(Self.seconds(base) + TimeInterval(frame) * DiarizerPreset.frameDuration, end)
        }
        var cueIndex = NoteRecordingState.current(noteFolder: noteFolderURL).nextCueIndex
        return try entries.map { entry in
            switch entry {
            case .gap(let start, let end):
                return .gap(start: noteTime(start), end: noteTime(end))
            case .block(let block):
                let segment = PendingSegment(
                    cueIndex: cueIndex, startSec: noteTime(block.startFrame),
                    endSec: noteTime(block.endFrame), speaker: block.speaker, continuation: false)
                let start = block.startFrame * CutConstants.frameSamples
                let end = min(block.endFrame * CutConstants.frameSamples, pcm.count)
                try transcription.stage(segment, pcm: Array(pcm[start..<end]))
                cueIndex += 1
                return .segment(segment)
            }
        }
    }

    // MARK: - Phase 2 (transcribe everything, then done)

    /// Queues the timeline in order and returns once all of it is in the
    /// transcript. Offline or signed out that can take as long as it likes:
    /// quitting is safe, and `resumePhase2` continues after a relaunch.
    private func runPhase2(
        fileName: String, timeline: [Phase1.Entry], session: Int,
        offset: TimeInterval, end: TimeInterval
    ) async {
        transcription.append(
            .sessionStart(n: session, wallClock: .now, offset: offset), owner: self)
        for entry in timeline {
            switch entry {
            case .gap(let start, let end):
                transcription.append(.gap(start: start, end: end), owner: self)
            case .segment(let segment):
                lastImportedCue = max(lastImportedCue, segment.cueIndex)
                transcription.enqueue(segment, owner: self)
            }
        }
        transcription.append(.sessionEnd(n: session, wallClock: .now, offset: end), owner: self)
        await transcribeAll(
            fileName: fileName, count: timeline.count { if case .segment = $0 { true } else { false } })
    }

    /// Relaunch recovery for a phase-2 marker: transcribes the segments
    /// still on disk, clears the marker. No-op without a phase-2 marker.
    public func resumePhase2() async throws {
        guard !running else { return }
        let state = NoteRecordingState.current(noteFolder: noteFolderURL)
        guard let active = state.activeImport, active.phase == 2 else { return }
        running = true
        defer { running = false }
        let count = transcription.restorePending(owner: self)
        if count > 0 {
            // The session-end note only ever existed in the memory of the
            // process that quit; close the session behind the re-queued cues.
            transcription.append(
                .sessionEnd(
                    n: state.sessionCount, wallClock: state.lastSessionEnd ?? .now,
                    offset: Self.seconds(state.totalSamples)), owner: self)
            await transcribeAll(fileName: active.fileName, count: count)
        }
        try NoteRecordingState.update(noteFolder: noteFolderURL) { state in
            state.imports[active.fileName]?.status = .done
            state.activeImport = nil
        }
        emit(active.fileName, .finished)
    }

    private func transcribeAll(fileName: String, count: Int) async {
        activeFileName = fileName
        transcribed = 0
        toTranscribe = count
        emitTranscribing()
        await transcription.waitUntilComplete(owner: self)
    }

    private func emitTranscribing() {
        emit(
            activeFileName,
            .transcribing(
                done: transcribed, total: toTranscribe, hold: transcription.status.hold))
    }

    /// Relaunch recovery for a phase-1 marker: truncate audio.webm back to
    /// baseSamples (only when the import actually touched the file), drop
    /// the segments it staged, mark the file failed, clear the marker. No-op
    /// otherwise.
    public static func rollbackStalePhase1(noteFolder: URL) throws {
        let state = NoteRecordingState.current(noteFolder: noteFolder)
        guard let active = state.activeImport, active.phase == 1 else { return }
        let audioURL = NoteLayout.audioURL(noteFolder: noteFolder)
        if !active.audioTouched {
            // Phase 1 died before its encoder ever opened audio.webm (the
            // bookkeeping probe threw, say): whatever the file holds is not
            // this import's — truncating would cut real audio, e.g. a
            // crashed live session's. Clear the marker, leave the bytes.
        } else if active.baseSamples == 0 {
            try? FileManager.default.removeItem(at: audioURL)
        } else if FileManager.default.fileExists(atPath: audioURL.path) {
            // The appended session's first cluster starts exactly at the
            // base timeline position; truncating at its byte offset restores
            // the pre-import file (clusters are self-contained).
            let baseMs = Double(active.baseSamples) / Double(CutConstants.sampleRate) * 1000
            let probe = try OpusWebMDecoder(fileURL: audioURL)
            if let cluster = probe.clusterIndex.first(where: { $0.time * 1000 >= baseMs - 1 }) {
                let handle = try FileHandle(forWritingTo: audioURL)
                defer { try? handle.close() }
                try handle.truncate(atOffset: UInt64(cluster.byteOffset))
            }
        }
        // Cue numbers are only used up once phase 2 begins.
        PendingSegment.removeAll(from: state.nextCueIndex, noteFolder: noteFolder)
        try NoteRecordingState.update(noteFolder: noteFolder) { state in
            state.imports[active.fileName] = .init(status: .failed)
            state.activeImport = nil
        }
    }
}

public enum ImportPipelineError: Error, Equatable {
    case importAlreadyRunning
    case noAudio
    /// A crashed live session awaits recovery (`state.activeSession` is
    /// stale); importing now would corrupt its unrecovered audio.
    case recordingRecoveryPending
    /// A leftover phase-2 marker must drain via `resumePhase2()` before a
    /// new import may claim the marker.
    case resumePending
}

// MARK: - Transcription

extension ImportPipeline: TranscriptionQueueOwner {
    func transcriptionQueue(did event: TranscriptionQueue.Event) {
        switch event {
        case .transcribed: break
        case .written:
            transcribed += 1
            emitTranscribing()
        case .statusChanged:
            emitTranscribing()
        }
    }
}

extension ImportPipeline: TranscriptFixerHost {
    public func fixerWillStartPass() {
        transcription.beginFixerPass()
    }

    @discardableResult
    public func fixerDidCompletePass() -> Int {
        transcription.endFixerPass()
    }
}
