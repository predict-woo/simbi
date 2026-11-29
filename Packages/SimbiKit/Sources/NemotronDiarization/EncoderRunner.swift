import Accelerate
@preconcurrency import CoreML
import Foundation

/// The Neural Engine encoder step: [speaker cache, FIFO, chunk + look-ahead] (n x 512) -> speaker logits (8n x 8).
///
/// A multifunction model (one function `len_<L>` per length bucket) in the Neural Engine formulation: float16,
/// channels first, `sequence` (1, 512, 1, L) + `key_bias` (1, L, 1, 1) + `valid` (1, 1, 1, L) -> `logits`
/// (1, 8, 8, L). Each step runs the smallest bucket that holds it, zero-padded and masked. Selecting a function
/// by name (`MLModelConfiguration.functionName`) is what needs macOS 15.
///
/// `EncoderModels` holds the loaded functions; `EncoderRunner` owns the per-step buffers.
final class EncoderModels {
    let bucketLengths: [Int]
    let hidden: Int
    let numSpeakers: Int
    let upsample: Int
    fileprivate var models: [Int: MLModel] = [:]  // by bucket length

    var maxLength: Int { bucketLengths.last! }

    init(url: URL, buckets: [Int], hidden: Int, numSpeakers: Int, upsample: Int) throws {
        guard !buckets.isEmpty else { throw DiarizationError.invalidBundle("no length buckets") }
        bucketLengths = buckets.sorted()
        self.hidden = hidden
        self.numSpeakers = numSpeakers
        self.upsample = upsample
        // loading mostly waits on the compiler service: the buckets load ~10x faster in parallel
        let lengths = bucketLengths
        let loaded = ConcurrentSlots<Result<MLModel, Error>>(count: lengths.count)
        DispatchQueue.concurrentPerform(iterations: lengths.count) { i in
            let configuration = MLModelConfiguration()
            configuration.computeUnits = .cpuAndNeuralEngine
            configuration.functionName = "len_\(lengths[i])"
            loaded[i] = Result { try MLModel(contentsOf: url, configuration: configuration) }
        }
        for (i, length) in lengths.enumerated() { models[length] = try loaded[i]!.get() }
    }

    /// First prediction of every bucket, concurrently.
    func warmUp() throws {
        let lengths = Array(models.keys).sorted()
        let models = self.models
        let hidden = self.hidden
        let errors = ConcurrentSlots<Error>(count: lengths.count)
        DispatchQueue.concurrentPerform(iterations: lengths.count) { i in
            do {
                let n = lengths[i]
                let inputs: [String: MLFeatureValue] = [
                    "sequence": MLFeatureValue(
                        multiArray: try MLMultiArray(shape: [1, hidden, 1, n] as [NSNumber], dataType: .float16)),
                    "key_bias": MLFeatureValue(
                        multiArray: try MLMultiArray(shape: [1, n, 1, 1] as [NSNumber], dataType: .float16)),
                    "valid": MLFeatureValue(
                        multiArray: try MLMultiArray(shape: [1, 1, 1, n] as [NSNumber], dataType: .float16)),
                ]
                _ = try models[n]!.prediction(from: try MLDictionaryFeatureProvider(dictionary: inputs))
            } catch {
                errors[i] = error
            }
        }
        if let error = (0..<lengths.count).lazy.compactMap({ errors[$0] }).first { throw error }
    }
}

/// One result slot per `concurrentPerform` iteration. Each iteration writes only its own index, and the slots
/// are read after the loop returns, so the raw buffer needs no lock.
private final class ConcurrentSlots<Value>: @unchecked Sendable {
    private let buffer: UnsafeMutableBufferPointer<Value?>

    init(count: Int) {
        buffer = .allocate(capacity: count)
        buffer.initialize(repeating: nil)
    }

    deinit {
        _ = buffer.deinitialize()
        buffer.deallocate()
    }

    subscript(index: Int) -> Value? {
        get { buffer[index] }
        set { buffer[index] = newValue }
    }
}

/// Per-diarizer input/output buffers for `EncoderModels` (no per-step allocation).
final class EncoderRunner {
    /// One length bucket: float16 channel-first inputs, (1, speakers, upsample, L) float16 output.
    private final class Bucket {
        let length: Int
        let model: MLModel
        let sequence: MLMultiArray  // (1, hidden, 1, L)
        let keyBias: MLMultiArray  // (1, L, 1, 1)
        let valid: MLMultiArray  // (1, 1, 1, L)
        let logits: MLMultiArray  // (1, speakers, upsample, L)
        var maskedFrom = -1  // valid length the key bias currently encodes

        init(length: Int, model: MLModel, hidden: Int, numSpeakers: Int, upsample: Int) throws {
            self.length = length
            self.model = model
            sequence = try MLMultiArray(shape: [1, hidden, 1, length] as [NSNumber], dataType: .float16)
            keyBias = try MLMultiArray(shape: [1, length, 1, 1] as [NSNumber], dataType: .float16)
            valid = try MLMultiArray(shape: [1, 1, 1, length] as [NSNumber], dataType: .float16)
            logits = try MLMultiArray(
                shape: [1, numSpeakers, upsample, length] as [NSNumber], dataType: .float16)
            // The step writes and reads these as dense blocks: refuse a padded layout rather than scramble.
            guard Self.isDense(sequence), Self.isDense(logits) else {
                throw DiarizationError.model("non-contiguous encoder buffers for length \(length)")
            }
        }

        private static func isDense(_ array: MLMultiArray) -> Bool {
            var expected = 1
            for (dim, stride) in zip(array.shape.reversed(), array.strides.reversed()) {
                guard stride.intValue == expected else { return false }
                expected *= dim.intValue
            }
            return true
        }
    }

    let models: EncoderModels
    private var buckets: [Bucket] = []
    private var transposed: [Float]  // hidden x L staging for the input
    private let sequenceStorage: UnsafeMutablePointer<Float>
    private let logitsStorage: UnsafeMutablePointer<Float>
    static let negativeBias: Float = -1e4

    var maxLength: Int { models.maxLength }

    init(models: EncoderModels) throws {
        self.models = models
        let maxLength = models.maxLength
        let hidden = models.hidden
        let outRow = models.upsample * models.numSpeakers
        sequenceStorage = .allocate(capacity: maxLength * hidden)
        sequenceStorage.initialize(repeating: 0, count: maxLength * hidden)
        logitsStorage = .allocate(capacity: maxLength * outRow)
        logitsStorage.initialize(repeating: 0, count: maxLength * outRow)
        transposed = [Float](repeating: 0, count: hidden * maxLength)
        for length in models.bucketLengths {
            buckets.append(
                try Bucket(
                    length: length, model: models.models[length]!, hidden: hidden,
                    numSpeakers: models.numSpeakers, upsample: models.upsample))
        }
    }

    deinit {
        sequenceStorage.deallocate()
        logitsStorage.deallocate()
    }

    /// Row-major (maxLength x hidden) input buffer; the caller writes the first n rows before `run(length:)`.
    var sequence: UnsafeMutablePointer<Float> { sequenceStorage }

    /// Warms every bucket up, then runs each once through this runner's own buffers.
    func warmUp() throws {
        try models.warmUp()
        for b in models.bucketLengths { _ = try run(length: b) }
    }

    /// Runs the step on the first `n` rows of `sequence`: rows -> channel-first float16 (padding zeroed), mask,
    /// predict, output back to fp32. Returns the (8n x numSpeakers) logits.
    func run(length n: Int) throws -> UnsafeBufferPointer<Float> {
        guard n > 0 && n <= maxLength else {
            throw DiarizationError.invalidState("step length \(n) outside 1...\(maxLength)")
        }
        let hidden = models.hidden
        let s = models.numSpeakers
        let k = models.upsample
        let bucket = buckets.first { $0.length >= n }!
        let L = bucket.length
        // (n x hidden) fp32 rows -> (hidden x L) fp32, zero padded, -> fp16
        transposed.withUnsafeMutableBufferPointer { t in
            vDSP_mtrans(sequenceStorage, 1, t.baseAddress!, 1, vDSP_Length(hidden), vDSP_Length(n))
            if n < L {  // mtrans wrote a dense (hidden x n) block: spread rows to stride L, back to front
                for c in stride(from: hidden - 1, through: 1, by: -1) {
                    let src = t.baseAddress! + c * n
                    let dst = t.baseAddress! + c * L
                    memmove(dst, src, n * MemoryLayout<Float>.size)
                    (t.baseAddress! + c * L + n).update(repeating: 0, count: L - n)
                }
                (t.baseAddress! + n).update(repeating: 0, count: L - n)
            }
            bucket.sequence.withUnsafeMutableBytes { raw, _ in
                var src = vImage_Buffer(
                    data: t.baseAddress!, height: 1, width: vImagePixelCount(hidden * L), rowBytes: hidden * L * 4)
                var dst = vImage_Buffer(
                    data: raw.baseAddress!, height: 1, width: vImagePixelCount(hidden * L), rowBytes: hidden * L * 2)
                vImageConvert_PlanarFtoPlanar16F(&src, &dst, 0)
            }
        }
        if bucket.maskedFrom != n {
            bucket.keyBias.withUnsafeMutableBufferPointer(ofType: Float16.self) { bias, _ in
                for i in 0..<L { bias[i] = i < n ? 0 : Float16(Self.negativeBias) }
            }
            bucket.valid.withUnsafeMutableBufferPointer(ofType: Float16.self) { valid, _ in
                for i in 0..<L { valid[i] = i < n ? 1 : 0 }
            }
            bucket.maskedFrom = n
        }
        let inputs = try MLDictionaryFeatureProvider(dictionary: [
            "sequence": MLFeatureValue(multiArray: bucket.sequence),
            "key_bias": MLFeatureValue(multiArray: bucket.keyBias),
            "valid": MLFeatureValue(multiArray: bucket.valid),
        ])
        let options = MLPredictionOptions()
        options.outputBackings = ["logits": bucket.logits]
        let result = try bucket.model.prediction(from: inputs, options: options)
        // CoreML "may not use the specified backing object" (MLPredictionOptions.h): when the returned array
        // isn't ours, read that one instead, by its own strides and type. (Deviation from upstream, which
        // always reads the backing.)
        var logits = bucket.logits
        if let returned = result.featureValue(for: "logits")?.multiArrayValue, returned !== bucket.logits {
            logits = returned
        }
        try Self.copyLogits(from: logits, rows: n, upsample: k, speakers: s, into: logitsStorage)
        return UnsafeBufferPointer(start: logitsStorage, count: n * k * s)
    }

    /// (1, speakers, upsample, >= rows) logits -> row-major (rows * upsample, speakers) fp32, indexed by the
    /// array's own strides. For the dense float16 backing this is exactly upstream's readback.
    static func copyLogits(
        from array: MLMultiArray, rows n: Int, upsample k: Int, speakers s: Int, into out: UnsafeMutablePointer<Float>
    ) throws {
        let shape = array.shape.map(\.intValue)
        let strides = array.strides.map(\.intValue)
        guard shape.count == 4, shape[1] == s, shape[2] == k, shape[3] >= n else {
            throw DiarizationError.model("unexpected logits shape \(shape)")
        }
        let speakerStride = strides[1]
        let rowStride = strides[2]
        let frameStride = strides[3]
        switch array.dataType {
        case .float16:
            array.withUnsafeBytes { raw in
                let base = raw.baseAddress!.assumingMemoryBound(to: Float16.self)
                for spk in 0..<s {
                    for j in 0..<k {
                        let row = base + spk * speakerStride + j * rowStride
                        for i in 0..<n { out[(i * k + j) * s + spk] = Float(row[i * frameStride]) }
                    }
                }
            }
        case .float32:
            array.withUnsafeBytes { raw in
                let base = raw.baseAddress!.assumingMemoryBound(to: Float.self)
                for spk in 0..<s {
                    for j in 0..<k {
                        let row = base + spk * speakerStride + j * rowStride
                        for i in 0..<n { out[(i * k + j) * s + spk] = row[i * frameStride] }
                    }
                }
            }
        default:
            throw DiarizationError.model("unexpected logits type \(array.dataType.rawValue)")
        }
    }
}
