import Foundation
import Testing

@testable import NemotronDiarization
@testable import SimbiAudio

/// Smoke test of the real Neural Engine runtime on the installed model.
/// Opt-in (`SIMBI_REAL_MODEL_TESTS=1`): CI has no model, and a debug test
/// binary recompiles the model for the Neural Engine (~75 s) after every
/// rebuild. Run it after touching NemotronDiarization or the pooling.
@Suite(
    "Nemotron runtime on the installed model",
    .enabled(if: ProcessInfo.processInfo.environment["SIMBI_REAL_MODEL_TESTS"] == "1"),
    .serialized)
struct NemotronRuntimeTests {
    /// 20 s of deterministic, speech-like noise bursts (no audio device).
    private func signal() -> [Float] {
        var generator = SplitMix(seed: 7)
        return (0..<(20 * 16_000)).map { i in
            let envelope: Float = (i / 8_000) % 3 == 2 ? 0 : 0.3
            return envelope * (Float(generator.next() % 2_000) / 1_000 - 1)
        }
    }

    private func streamed(_ diarizer: StreamingDiarizer, _ audio: [Float], block: Int) throws -> [Float] {
        diarizer.reset()
        var logits: [Float] = []
        var start = 0
        while start < audio.count {
            let end = min(start + block, audio.count)
            logits += try diarizer.push(Array(audio[start..<end])).logits
            start = end
        }
        return logits + (try diarizer.finish().logits)
    }

    @Test("10 ms rows track the audio exactly and don't depend on push size")
    func rowsAndPushSize() async throws {
        let store = NemotronModelStore.shared
        try #require(store.isInstalled, "install the model first (launch Simbi once)")
        let loaded = try await LoadedDiarizer.load(bundleURL: store.bundleURL)
        let audio = signal()
        let whole = try streamed(loaded.diarizer, audio, block: audio.count)
        let small = try streamed(loaded.diarizer, audio, block: 160)
        #expect(whole.count == audio.count / 160 * DiarizerPreset.numSpeakers)
        #expect(whole.count == small.count)
        #expect(zip(whole, small).allSatisfy { $0.bitPattern == $1.bitPattern })
        #expect(whole.allSatisfy { $0.isFinite })
    }

    @Test("pooled import output covers every 80 ms frame with probabilities")
    func pooledFrames() async throws {
        let store = NemotronModelStore.shared
        try #require(store.isInstalled, "install the model first (launch Simbi once)")
        let loaded = try await LoadedDiarizer.load(bundleURL: store.bundleURL)
        let audio = signal()
        let probabilities = try await loaded.diarize(audio)
        let frames = (audio.count + DiarizerPreset.frameSamples - 1) / DiarizerPreset.frameSamples
        #expect(probabilities.count == frames * DiarizerPreset.numSpeakers)
        #expect(probabilities.allSatisfy { $0 >= 0 && $0 <= 1 })
    }
}

/// Small deterministic generator, so the signal is the same on every run.
private struct SplitMix {
    var state: UInt64
    init(seed: UInt64) { state = seed }
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}
