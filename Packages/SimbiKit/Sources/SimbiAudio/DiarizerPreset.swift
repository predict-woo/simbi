import Foundation
import NemotronDiarization

/// Simbi's diarizer configuration and the timing constants the cut-point
/// engine builds on (docs/recording-algorithm.md §1–3): Nemotron-3-Diarization,
/// an 8-speaker streaming Sortformer, in the model card's low-latency mode —
/// 9-frame (0.72 s) chunks plus 4 frames (0.32 s) of look-ahead, the most
/// accurate of its streaming modes.
public enum DiarizerPreset {
    public static let mode = StreamingMode.lowLatency

    /// Speaker slots per frame. A loaded bundle is checked against it.
    public static let numSpeakers = 8

    /// 16 kHz — the pipeline-wide sample rate.
    public static let sampleRate = 16_000

    /// 10 ms mel frames per 80 ms encoder frame (also the model's 10 ms
    /// output rows per frame). A loaded bundle is checked against it.
    public static let subsamplingFactor = 8

    /// The model's mel hop: 10 ms.
    static let melHopSamples = 160

    /// Samples covered by one diarizer output frame (1280).
    public static var frameSamples: Int { subsamplingFactor * melHopSamples }

    /// Exactly 0.08 s per finalized frame, as an exact `Double` quotient of
    /// integers: cue timestamps are built from it.
    public static var frameDuration: TimeInterval {
        TimeInterval(frameSamples) / TimeInterval(sampleRate)
    }

    /// Frames finalized per model step — they arrive in bursts of this many.
    public static var chunkFrames: Int { mode.chunkLength }

    /// 1.04 s: chunk + look-ahead. Test seam; the pipeline uses frame counts.
    public static var outputLatency: TimeInterval {
        TimeInterval(mode.chunkLength + mode.rightContext) * frameDuration
    }

    /// Samples that must be fed past a chunk's first frame before the chunk
    /// finalizes: its 13 frames of chunk + look-ahead plus the STFT window
    /// overhang (400-sample window minus the 256-sample frame offset).
    /// Exact for every chunk but the first, which needs 104 fewer.
    public static var chunkReadySamples: Int {
        (mode.chunkLength + mode.rightContext) * frameSamples + 400 - 256
    }
}
