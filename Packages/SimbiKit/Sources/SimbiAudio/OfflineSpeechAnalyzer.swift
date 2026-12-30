import FluidAudio
import Foundation

/// Batch VAD + diarization over a whole imported file, aligned onto the
/// 80 ms record grid the import block builder consumes.
public protocol OfflineAnalyzing: Sendable {
    /// Loads models (downloads on first use). Idempotent.
    func prepare() async throws
    /// One record per 80 ms frame covering `samples`.
    func analyze(_ samples: [Float]) async throws -> [ImportFrameRecord]
}

/// Runs Silero VAD in batch mode and the Nemotron diarizer over an imported
/// file's samples, then maps both onto `ImportFrameRecord`s. The diarizer
/// streams the whole file exactly as live audio would be (same frames, same
/// arrival-ordered slots), on a diarizer checked out of `SpeechModelPool`
/// only for the length of the analysis.
public final class OfflineSpeechAnalyzer: OfflineAnalyzing, @unchecked Sendable {
    private var vadManager: VadManager?
    private var diarizerReady = false

    public init() {}

    public func prepare() async throws {
        if vadManager == nil { vadManager = try await SpeechModelPool.shared.vadManager() }
        if !diarizerReady {
            try await SpeechModelPool.shared.preloadDiarizer()
            diarizerReady = true
        }
    }

    public func analyze(_ samples: [Float]) async throws -> [ImportFrameRecord] {
        guard let vadManager, diarizerReady else { throw OfflineAnalyzerError.notPrepared }
        // Batch VAD: one result per 4096-sample chunk, in order.
        let vadResults = try await vadManager.process(samples)
        let verdicts = vadResults.map { $0.probability >= CutConstants.vadThreshold }
        let diarizer = try await SpeechModelPool.shared.checkOutDiarizer()
        let predictions = try await diarizer.diarize(samples)
        // Only a diarizer that worked goes back to the pool.
        SpeechModelPool.shared.checkIn(diarizer)
        return Self.assembleRecords(
            chunkVerdicts: verdicts,
            predictions: predictions,
            sampleCount: samples.count)
    }

    /// Pure grid alignment (unit-tested): a frame's VAD verdict comes from
    /// the chunk containing its midpoint (same rule as
    /// `RecordingPipeline.releaseRecords`), its dominant slot from
    /// `labelFrame` over the frame's `speakers` probabilities. Missing tail
    /// chunks/frames read as silence / nil dominant.
    static func assembleRecords(
        chunkVerdicts: [Bool], predictions: [Float], sampleCount: Int,
        speakers: Int = DiarizerPreset.numSpeakers
    ) -> [ImportFrameRecord] {
        let frames =
            sampleCount / CutConstants.frameSamples
            + (sampleCount % CutConstants.frameSamples == 0 ? 0 : 1)
        let sortFrames = predictions.count / speakers
        return (0..<frames).map { f in
            let chunk =
                (f * CutConstants.frameSamples + CutConstants.frameSamples / 2)
                / CutConstants.vadChunkSamples
            let vad = chunk < chunkVerdicts.count && chunkVerdicts[chunk]
            var slot: Int?
            if f < sortFrames {
                slot = labelFrame(probabilities: predictions[(f * speakers)..<((f + 1) * speakers)]).slot
            }
            return ImportFrameRecord(vadActive: vad, dominantSlot: slot)
        }
    }
}

public enum OfflineAnalyzerError: Error {
    case notPrepared
}
