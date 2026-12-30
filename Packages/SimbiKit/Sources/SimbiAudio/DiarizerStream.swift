import Foundation
import NemotronDiarization
import SimbiKit

/// A contiguous run of finalized diarizer frames on the 80 ms grid.
public struct DiarizerFrames: Equatable, Sendable {
    /// Session-local index of the first frame.
    public let startFrame: Int
    public let frameCount: Int
    /// `frameCount × DiarizerPreset.numSpeakers` slot activity
    /// probabilities, row-major.
    public let probabilities: [Float]

    public init(startFrame: Int, frameCount: Int, probabilities: [Float]) {
        self.startFrame = startFrame
        self.frameCount = frameCount
        self.probabilities = probabilities
    }

    /// Live UI indicator: the dominant slot of the newest frame, nil when
    /// silent. Display-only (§1 fact 4).
    public var newestSpeaker: Int? {
        guard frameCount > 0 else { return nil }
        let speakers = probabilities.count / frameCount
        return labelFrame(probabilities: probabilities[(probabilities.count - speakers)...]).slot
    }
}

/// The diarizer as the pipeline sees it (guide §1/§3). Abstracted so
/// integration tests can script finalized-prediction streams; the real
/// implementation is `NemotronStream`.
///
/// Sendable so the pipeline actor may await `prepare()`; all streaming
/// calls are nevertheless confined to the pipeline actor.
public protocol DiarizerStream: AnyObject, Sendable {
    /// Acquires a loaded model (may download and compile on first use) and
    /// holds it until `release()`. Idempotent.
    func prepare() async throws
    /// Fresh streaming state for a new session — frame indices restart at 0
    /// and slot numbering may reshuffle.
    func resetSession()
    /// Feeds audio. Returns the frames it finalized — contiguous with the
    /// previous call's, in bursts of whole model chunks — or nil when none.
    func push(_ samples: [Float]) throws -> DiarizerFrames?
    /// Ends the session: returns every remaining frame (§1 fact 7).
    func finish() throws -> DiarizerFrames?
    /// Hands the model back; a later `prepare()` acquires one again.
    func release()
}

public enum DiarizerStreamError: Error {
    case notPrepared
}

/// Production diarizer: Nemotron-3-Diarization on the Neural Engine, checked
/// out of `SpeechModelPool` from `prepare()` until `release()` (the pipeline
/// holds it for one recording session, so idle notes pin no model).
/// @unchecked: the pipeline actor confines every call.
public final class NemotronStream: DiarizerStream, @unchecked Sendable {
    private var loaded: LoadedDiarizer?
    private var pooler = FramePooler()

    public init() {}

    public func prepare() async throws {
        guard loaded == nil else { return }
        loaded = try await SpeechModelPool.shared.checkOutDiarizer()
    }

    public func resetSession() {
        loaded?.diarizer.reset()
        pooler = FramePooler()
    }

    public func push(_ samples: [Float]) throws -> DiarizerFrames? {
        pooler.absorb(try run { try $0.push(samples) })
    }

    public func finish() throws -> DiarizerFrames? {
        pooler.absorb(try run { try $0.finish() }, isFinal: true)
    }

    /// A diarizer that failed is let go, so it can't fail the next recording
    /// as well.
    private func run(
        _ step: (StreamingDiarizer) throws -> StreamingDiarizer.Output
    ) throws -> StreamingDiarizer.Output {
        guard let loaded else { throw DiarizerStreamError.notPrepared }
        do {
            return try step(loaded.diarizer)
        } catch {
            self.loaded = nil
            throw error
        }
    }

    public func release() {
        guard let loaded else { return }
        self.loaded = nil
        SpeechModelPool.shared.checkIn(loaded)
    }
}

/// Folds the model's 10 ms speaker logits onto the 80 ms record grid: one
/// probability vector per frame, the sigmoid averaged over the frame's 8
/// rows (summed in order, then divided — the pooling the model itself uses
/// for its speaker cache). Rows of a not-yet-complete frame carry over to the
/// next call; at the end of the stream a partial frame averages what it has.
struct FramePooler {
    private let speakers: Int
    private let rowsPerFrame: Int
    private var emittedFrames = 0
    private var sums: [Float]
    private var pendingRows = 0

    init(
        speakers: Int = DiarizerPreset.numSpeakers,
        rowsPerFrame: Int = DiarizerPreset.subsamplingFactor
    ) {
        self.speakers = speakers
        self.rowsPerFrame = rowsPerFrame
        sums = [Float](repeating: 0, count: speakers)
    }

    mutating func absorb(_ output: StreamingDiarizer.Output, isFinal: Bool = false) -> DiarizerFrames? {
        absorb(logits: output.logits, rows: output.numFrames, isFinal: isFinal)
    }

    mutating func absorb(logits: [Float], rows: Int, isFinal: Bool = false) -> DiarizerFrames? {
        precondition(logits.count == rows * speakers, "logits do not match \(rows) rows of \(speakers) speakers")
        var probabilities: [Float] = []
        probabilities.reserveCapacity((rows / rowsPerFrame + 1) * speakers)
        for row in 0..<rows {
            for spk in 0..<speakers {
                let probability = 1 / (1 + expf(-logits[row * speakers + spk]))
                sums[spk] = pendingRows == 0 ? probability : sums[spk] + probability
            }
            pendingRows += 1
            if pendingRows == rowsPerFrame {
                emitFrame(into: &probabilities)
            }
        }
        if isFinal, pendingRows > 0 {
            emitFrame(into: &probabilities)
        }
        let count = probabilities.count / speakers
        guard count > 0 else { return nil }
        let frames = DiarizerFrames(
            startFrame: emittedFrames, frameCount: count, probabilities: probabilities)
        emittedFrames += count
        return frames
    }

    private mutating func emitFrame(into probabilities: inout [Float]) {
        for spk in 0..<speakers {
            probabilities.append(sums[spk] / Float(pendingRows))
        }
        pendingRows = 0
    }
}

/// One loaded Nemotron diarizer (Neural Engine programs plus its own step
/// buffers), owned by exactly one user at a time via `SpeechModelPool`.
/// @unchecked: ownership transfers wholesale between pool and user, and the
/// owner never shares it.
final class LoadedDiarizer: @unchecked Sendable {
    let diarizer: StreamingDiarizer

    private init(_ diarizer: StreamingDiarizer) {
        self.diarizer = diarizer
    }

    /// Loads, validates and warms up the bundle at `bundleURL` off the
    /// cooperative pool. The first load blocks for about a minute while macOS
    /// compiles the model for the Neural Engine; the compile is cached per
    /// app and macOS build (it survives app updates), except for debuggable
    /// (`get-task-allow`) binaries, which recompile after every rebuild.
    static func load(bundleURL: URL) async throws -> LoadedDiarizer {
        try await runDetached {
            let start = ContinuousClock.now
            defer {
                Log.recording.info("Nemotron diarizer load took \(ContinuousClock.now - start)")
            }
            let diarizer = try StreamingDiarizer(bundleURL: bundleURL, mode: DiarizerPreset.mode)
            guard diarizer.numSpeakers == DiarizerPreset.numSpeakers,
                diarizer.subsamplingFactor == DiarizerPreset.subsamplingFactor
            else {
                throw DiarizationError.invalidBundle(
                    "\(diarizer.numSpeakers) speakers × \(diarizer.subsamplingFactor) rows per frame,"
                        + " expected \(DiarizerPreset.numSpeakers) × \(DiarizerPreset.subsamplingFactor)")
            }
            try diarizer.warmUp()
            return LoadedDiarizer(diarizer)
        }
    }

    /// Whole-file diarization for imports: streams `samples` through a fresh
    /// session (identical to live streaming them) and returns the 80 ms frame
    /// probabilities. Runs off the cooperative pool — about a minute of
    /// Neural Engine work per hour of audio.
    func diarize(_ samples: [Float]) async throws -> [Float] {
        try await runDetached { [self] in
            diarizer.reset()
            defer { diarizer.reset() }
            var pooler = FramePooler()
            var probabilities: [Float] = []
            // Bounded pushes keep the diarizer's own audio buffer small.
            let block = 10 * DiarizerPreset.sampleRate
            try samples.withUnsafeBufferPointer { all in
                var start = 0
                while start < all.count {
                    let end = min(start + block, all.count)
                    let output = try diarizer.push(UnsafeBufferPointer(rebasing: all[start..<end]))
                    if let frames = pooler.absorb(output) {
                        probabilities += frames.probabilities
                    }
                    start = end
                }
            }
            if let frames = pooler.absorb(try diarizer.finish(), isFinal: true) {
                probabilities += frames.probabilities
            }
            return probabilities
        }
    }
}

/// Runs blocking work (model compilation, long inference) on a GCD thread so
/// it never starves Swift concurrency's cooperative pool.
func runDetached<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
        DispatchQueue.global(qos: .userInitiated).async {
            continuation.resume(with: Result { try work() })
        }
    }
}
