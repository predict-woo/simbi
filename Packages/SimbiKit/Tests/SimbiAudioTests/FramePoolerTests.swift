import Foundation
import Testing

@testable import SimbiAudio

@Suite("FramePooler: 10 ms logits onto the 80 ms grid")
struct FramePoolerTests {
    private func logit(_ probability: Float) -> Float { log(probability / (1 - probability)) }

    /// `rows` rows of 2 speakers, with per-row probabilities from `rowProbabilities`.
    private func logits(rows: Int, _ rowProbabilities: (Int) -> (Float, Float)) -> [Float] {
        (0..<rows).flatMap { row -> [Float] in
            let (first, second) = rowProbabilities(row)
            return [logit(first), logit(second)]
        }
    }

    @Test("averages the sigmoid of each frame's rows")
    func averagesRows() throws {
        var pooler = FramePooler(speakers: 2, rowsPerFrame: 4)
        // Frame 0: speaker 0 at 0.9 on every row; speaker 1 ramps 0.1…0.7.
        // Frame 1: both at 0.2.
        let input = logits(rows: 8) { row in
            row < 4 ? (0.9, 0.1 + 0.2 * Float(row)) : (0.2, 0.2)
        }
        let pooled = pooler.absorb(logits: input, rows: 8)
        let frames = try #require(pooled)
        #expect(frames.startFrame == 0)
        #expect(frames.frameCount == 2)
        let expected: [Float] = [0.9, 0.4, 0.2, 0.2]
        for (got, want) in zip(frames.probabilities, expected) {
            #expect(abs(got - want) < 1e-5)
        }
    }

    @Test("carries a partial frame into the next call, keeping frame numbering contiguous")
    func carriesPartialFrames() throws {
        var pooler = FramePooler(speakers: 2, rowsPerFrame: 4)
        let firstPooled = pooler.absorb(logits: logits(rows: 6) { _ in (0.8, 0.1) }, rows: 6)
        let first = try #require(firstPooled)
        #expect(first.startFrame == 0)
        #expect(first.frameCount == 1)
        // Two more rows complete frame 1, which mixes both calls' rows.
        let secondPooled = pooler.absorb(logits: logits(rows: 2) { _ in (0.4, 0.1) }, rows: 2)
        let second = try #require(secondPooled)
        #expect(second.startFrame == 1)
        #expect(second.frameCount == 1)
        #expect(abs(second.probabilities[0] - 0.6) < 1e-5)
    }

    @Test("emits nothing until a frame completes; the stream end flushes a partial frame")
    func finalPartialFrame() throws {
        var pooler = FramePooler(speakers: 2, rowsPerFrame: 4)
        let partial = pooler.absorb(logits: logits(rows: 3) { _ in (0.7, 0.3) }, rows: 3)
        #expect(partial == nil)
        let flushed = pooler.absorb(logits: [], rows: 0, isFinal: true)
        let last = try #require(flushed)
        #expect(last.startFrame == 0)
        #expect(last.frameCount == 1)
        #expect(abs(last.probabilities[0] - 0.7) < 1e-5)
        #expect(abs(last.probabilities[1] - 0.3) < 1e-5)
    }

    @Test("defaults to the model geometry: 8 speakers, 8 rows per frame")
    func modelGeometry() throws {
        var pooler = FramePooler()
        let rows = 9 * DiarizerPreset.subsamplingFactor  // one 0.72 s chunk
        let pooled = pooler.absorb(
            logits: [Float](repeating: 0, count: rows * DiarizerPreset.numSpeakers), rows: rows)
        let frames = try #require(pooled)
        #expect(frames.frameCount == DiarizerPreset.chunkFrames)
        #expect(frames.probabilities.count == DiarizerPreset.chunkFrames * DiarizerPreset.numSpeakers)
        #expect(frames.probabilities.allSatisfy { abs($0 - 0.5) < 1e-6 })
    }

    @Test("newestSpeaker is the dominant slot of the last frame")
    func newestSpeaker() {
        let silent = DiarizerFrames(startFrame: 0, frameCount: 1, probabilities: [0.1, 0.2, 0.3])
        #expect(silent.newestSpeaker == nil)
        let frames = DiarizerFrames(
            startFrame: 4, frameCount: 2, probabilities: [0.9, 0.1, 0.1, 0.2, 0.6, 0.8])
        #expect(frames.newestSpeaker == 2)
        #expect(DiarizerFrames(startFrame: 0, frameCount: 0, probabilities: []).newestSpeaker == nil)
    }
}
