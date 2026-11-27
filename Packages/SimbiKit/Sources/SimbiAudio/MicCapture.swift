// @preconcurrency: the tap block captures AVAudio types that AVFAudio
// doesn't mark Sendable; it runs serially on the engine's tap thread.
@preconcurrency import AVFoundation
import Foundation
import ObjCExceptionCatcher

/// Microphone capture (SPEC.md §3.1): AVAudioEngine input-node tap,
/// converted to the pipeline format (16 kHz mono Float32) and delivered as
/// an AsyncStream of sample batches. `MixedCapture` mixes this stream with
/// the system-audio tap's.
public final class MicCapture: @unchecked Sendable {
    public enum CaptureError: Error, CustomStringConvertible {
        case converterUnavailable
        /// The requested device UID isn't connected (or refused selection).
        case deviceUnavailable
        /// AVAudioEngine refused the input tap; carries its reason.
        case tapRejected(String)

        public var description: String {
            switch self {
            case .converterUnavailable: "the microphone's audio format can't be converted"
            case .deviceUnavailable: "the microphone isn't available"
            case .tapRejected(let reason): "the microphone refused its audio format (\(reason))"
            }
        }
    }

    private let engine = AVAudioEngine()
    private var continuation: AsyncStream<[Float]>.Continuation?

    public init() {}

    /// Starts the tap and returns the 16 kHz mono batch stream. The stream
    /// finishes when `stop()` is called. `deviceUID` selects a specific
    /// input device; nil follows the system default.
    public func start(deviceUID: String? = nil) throws -> AsyncStream<[Float]> {
        let input = engine.inputNode
        if let deviceUID {
            // Must happen before the first format query — selecting the
            // device changes the input node's hardware format.
            guard var deviceID = AudioInputDevices.deviceID(forUID: deviceUID),
                let audioUnit = input.audioUnit,
                AudioUnitSetProperty(
                    audioUnit, kAudioOutputUnitProperty_CurrentDevice,
                    kAudioUnitScope_Global, 0, &deviceID,
                    UInt32(MemoryLayout<AudioDeviceID>.size)) == noErr
            else {
                throw CaptureError.deviceUnavailable
            }
        }
        guard
            let tapFormat = Self.tapFormat(
                hardware: input.inputFormat(forBus: 0), client: input.outputFormat(forBus: 0)),
            let targetFormat = AudioResampling.pipelineFormat,
            AVAudioConverter(from: tapFormat, to: targetFormat) != nil
        else {
            throw CaptureError.converterUnavailable
        }

        let (stream, continuation) = AsyncStream.makeStream(of: [Float].self)
        self.continuation = continuation
        let resampler = TapResampler(target: targetFormat)

        do {
            try SimbiObjC.catchException {
                input.installTap(onBus: 0, bufferSize: 1024, format: tapFormat) { [weak self] buffer, _ in
                    guard let self, let samples = resampler.convert(buffer) else { return }
                    self.continuation?.yield(samples)
                }
            }
        } catch {
            abandon()
            throw CaptureError.tapRejected(error.localizedDescription)
        }

        engine.prepare()
        do {
            try engine.start()
        } catch {
            input.removeTap(onBus: 0)
            abandon()
            throw error
        }
        return stream
    }

    /// Stops the tap and finishes the stream (delivering everything already
    /// yielded first — the pipeline drains before its stop sequence).
    public func stop() {
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        continuation?.finish()
        continuation = nil
    }

    private func abandon() {
        continuation?.finish()
        continuation = nil
    }

    /// The input tap's format: the input node's client format, unless its
    /// sample rate disagrees with the hardware's, in which case the same
    /// layout at the hardware rate. After a device switch the client format
    /// can still describe the previous device (a Bluetooth default's 24 kHz
    /// while the selected mic runs at 48 kHz), and AVAudioEngine raises an
    /// Objective-C exception for a tap whose rate isn't the hardware's.
    static func tapFormat(hardware: AVAudioFormat, client: AVAudioFormat) -> AVAudioFormat? {
        guard hardware.sampleRate > 0, client.channelCount > 0 else { return nil }
        if client.sampleRate == hardware.sampleRate { return client }
        if let layout = client.channelLayout {
            return AVAudioFormat(
                commonFormat: client.commonFormat, sampleRate: hardware.sampleRate,
                interleaved: client.isInterleaved, channelLayout: layout)
        }
        return AVAudioFormat(
            commonFormat: client.commonFormat, sampleRate: hardware.sampleRate,
            channels: client.channelCount, interleaved: client.isInterleaved)
    }
}

/// The tap's converter to the pipeline format, rebuilt whenever buffers
/// arrive in a format other than the one it converts from. Only the
/// engine's tap thread calls it, one buffer at a time.
private final class TapResampler: @unchecked Sendable {
    private let target: AVAudioFormat
    private var converter: AVAudioConverter?

    init(target: AVAudioFormat) {
        self.target = target
    }

    func convert(_ buffer: AVAudioPCMBuffer) -> [Float]? {
        if converter?.inputFormat != buffer.format {
            converter = AVAudioConverter(from: buffer.format, to: target)
        }
        guard let converter else { return nil }
        return AudioResampling.convert(buffer, using: converter, to: target)
    }
}
