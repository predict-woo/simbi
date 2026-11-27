import Foundation

/// Chunking of a stream, identical to the model card's streaming generator (HF processor).
extension StreamingMode {
    /// Samples the first chunk needs (centered analysis windows).
    func samplesFirstChunk(factor: Int) -> Int {
        ((chunkLength + rightContext) * factor - 1) * FeatureExtractor.hop + FeatureExtractor.winLength / 2
    }

    /// Samples every later chunk spans (uncentered windows), from `chunkStart` of its first mel frame.
    func samplesPerChunk(factor: Int) -> Int {
        (chunkLength + rightContext) * factor * FeatureExtractor.hop + FeatureExtractor.winLength
    }

    /// First audio sample of the chunk whose first mel frame is `melFrame`.
    static func chunkStart(_ melFrame: Int) -> Int { melFrame * FeatureExtractor.hop - FeatureExtractor.nFFT / 2 }
}

/// Encoder-rate probabilities of every step position: sigmoid averaged over each group of `factor` frames
/// (sequential sum then division, the order of the original's avg_pool1d).
func pooledProbabilities(
    _ logits: UnsafeBufferPointer<Float>, length: Int, factor: Int, numSpeakers s: Int
)
    -> [Float]
{
    var probs = [Float](repeating: 0, count: length * s)
    for i in 0..<length {
        for spk in 0..<s {
            var total: Float = 0
            for j in 0..<factor {
                let p = 1 / (1 + expf(-logits[(i * factor + j) * s + spk]))
                total = j == 0 ? p : total + p
            }
            probs[i * s + spk] = total / Float(factor)
        }
    }
    return probs
}
