import CoreML
import Foundation
import Testing

@testable import NemotronDiarization

/// `EncoderRunner.copyLogits`: the model output is (1, speakers, upsample, L);
/// the runner needs (rows * upsample, speakers) row-major, whatever layout and
/// type CoreML hands back.
@Suite("Encoder logits readback")
struct EncoderReadbackTests {
    private let speakers = 3
    private let upsample = 2
    private let length = 5

    /// The value stored for (speaker, row j, frame i): unique per position.
    private func value(_ spk: Int, _ j: Int, _ i: Int) -> Float { Float(spk * 100 + j * 10 + i) }

    private func expected(rows: Int) -> [Float] {
        var out = [Float](repeating: 0, count: rows * upsample * speakers)
        for spk in 0..<speakers {
            for j in 0..<upsample {
                for i in 0..<rows { out[(i * upsample + j) * speakers + spk] = value(spk, j, i) }
            }
        }
        return out
    }

    private func read(_ array: MLMultiArray, rows: Int) throws -> [Float] {
        let out = UnsafeMutablePointer<Float>.allocate(capacity: rows * upsample * speakers)
        defer { out.deallocate() }
        try EncoderRunner.copyLogits(from: array, rows: rows, upsample: upsample, speakers: speakers, into: out)
        return Array(UnsafeBufferPointer(start: out, count: rows * upsample * speakers))
    }

    @Test("the dense float16 backing reads as before")
    func denseFloat16() throws {
        let array = try MLMultiArray(
            shape: [1, speakers, upsample, length] as [NSNumber], dataType: .float16)
        array.withUnsafeMutableBufferPointer(ofType: Float16.self) { buffer, _ in
            for spk in 0..<speakers {
                for j in 0..<upsample {
                    for i in 0..<length { buffer[(spk * upsample + j) * length + i] = Float16(value(spk, j, i)) }
                }
            }
        }
        #expect(try read(array, rows: 4) == expected(rows: 4))
    }

    @Test("a padded float32 array CoreML returned instead is read by its strides")
    func paddedFloat32() throws {
        let paddedLength = 8  // each row padded past the 5 frames
        let count = speakers * upsample * paddedLength
        let storage = UnsafeMutablePointer<Float>.allocate(capacity: count)
        storage.initialize(repeating: -1, count: count)
        for spk in 0..<speakers {
            for j in 0..<upsample {
                for i in 0..<length { storage[(spk * upsample + j) * paddedLength + i] = value(spk, j, i) }
            }
        }
        let array = try MLMultiArray(
            dataPointer: storage, shape: [1, speakers, upsample, length] as [NSNumber], dataType: .float32,
            strides: [count, upsample * paddedLength, paddedLength, 1] as [NSNumber],
            deallocator: { $0.deallocate() })
        #expect(try read(array, rows: 5) == expected(rows: 5))
    }

    @Test("a wrong shape is an error, not garbage")
    func wrongShape() throws {
        let array = try MLMultiArray(shape: [1, speakers + 1, upsample, length] as [NSNumber], dataType: .float16)
        #expect(throws: DiarizationError.self) { try read(array, rows: 4) }
    }
}
