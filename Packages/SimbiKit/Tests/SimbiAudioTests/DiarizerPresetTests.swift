import Foundation
import Testing

@testable import NemotronDiarization
@testable import SimbiAudio

/// Pins the diarizer facts the recording algorithm is built on
/// (docs/recording-algorithm.md §1–3). If the model or its streaming mode
/// changes any of these, the cut-point engine's constants must be
/// re-derived — fail loudly.
@Suite("DiarizerPreset")
struct DiarizerPresetTests {
    @Test("frame duration is exactly 0.08 s (1280 samples at 16 kHz)")
    func frameArithmetic() {
        #expect(DiarizerPreset.sampleRate == 16_000)
        #expect(DiarizerPreset.frameDuration == 0.08)
        #expect(DiarizerPreset.frameSamples == 1280)
        #expect(DiarizerPreset.frameSamples == CutConstants.frameSamples)
        #expect(DiarizerPreset.melHopSamples == FeatureExtractor.hop)
    }

    @Test("low-latency mode: 9-frame bursts, 4 frames of look-ahead, 1.04 s output latency")
    func chunkGeometry() {
        #expect(DiarizerPreset.mode == .lowLatency)
        #expect(DiarizerPreset.chunkFrames == 9)
        #expect(DiarizerPreset.mode.rightContext == 4)
        #expect(abs(DiarizerPreset.outputLatency - 1.04) < 0.0001)
        #expect(DiarizerPreset.numSpeakers == 8)
    }

    @Test("chunkReadySamples matches the model's own chunk schedule")
    func chunkReadySamples() {
        let mode = DiarizerPreset.mode
        let factor = DiarizerPreset.subsamplingFactor
        // A later chunk whose first frame is f finalizes once samples through
        // chunkStart(f·8 mel frames) + samplesPerChunk are fed.
        for chunk in 1..<5 {
            let firstFrame = chunk * mode.chunkLength
            let ready = StreamingMode.chunkStart(firstFrame * factor) + mode.samplesPerChunk(factor: factor)
            #expect(ready == firstFrame * DiarizerPreset.frameSamples + DiarizerPreset.chunkReadySamples)
        }
        // The first, centered chunk needs fewer.
        #expect(mode.samplesFirstChunk(factor: factor) <= DiarizerPreset.chunkReadySamples)
    }

    /// §3 latency convention: frame f's result is available once
    /// samplesFed ≥ (f + L)·1280. The worst frame of every chunk is its
    /// first: ready 13.1 frames after it starts, so L = 14, not 13.
    @Test("wrapped diarizer latency bound is 14 frames (pipelineLatencyFrames)")
    func latencyBound() {
        let mode = DiarizerPreset.mode
        let factor = DiarizerPreset.subsamplingFactor
        let frameSamples = DiarizerPreset.frameSamples
        var worst = 0.0
        for chunk in 0..<40 {
            let firstFrame = chunk * mode.chunkLength
            let ready =
                chunk == 0
                ? mode.samplesFirstChunk(factor: factor)
                : StreamingMode.chunkStart(firstFrame * factor) + mode.samplesPerChunk(factor: factor)
            for frame in firstFrame..<(firstFrame + mode.chunkLength) {
                worst = max(worst, Double(ready) / Double(frameSamples) - Double(frame))
                #expect(ready <= (frame + CutConstants.pipelineLatencyFrames) * frameSamples)
            }
        }
        #expect(worst > Double(CutConstants.pipelineLatencyFrames - 1))
        // The wrapped VAD (≤ 4 frames) stays well ahead of the diarizer.
        #expect(CutConstants.pipelineLatencyFrames >= 4)
    }
}
