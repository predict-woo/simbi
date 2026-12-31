import Foundation
import SimbiKit
import os

/// Mixes the two 16 kHz mono capture streams into ONE (simple
/// sum with per-source gain, soft-clip limiter). The mic stream is the
/// clock: each mic batch pulls matching system-audio samples from a bounded
/// FIFO — zeros when the system side runs short, and backlog beyond
/// `maxBacklogSamples` is dropped (oldest first) so drift and memory stay
/// bounded. Pure state machine; the capture facade serializes access.
public struct AudioMixer: Sendable {
    public var micGain: Float
    public var systemGain: Float
    public let maxBacklogSamples: Int

    private var fifo: [Float] = []
    /// Read position into `fifo` (compacted lazily, avoids O(n) removeFirst).
    private var fifoStart = 0

    public init(
        micGain: Float = 1, systemGain: Float = 1,
        maxBacklogSamples: Int = CutConstants.sampleRate  // one second
    ) {
        self.micGain = micGain
        self.systemGain = systemGain
        self.maxBacklogSamples = maxBacklogSamples
    }

    /// Test seam: MixedCaptureTests asserts the backlog bound.
    public var backlog: Int { fifo.count - fifoStart }

    public mutating func pushSystem(_ samples: [Float]) {
        fifo.append(contentsOf: samples)
        let excess = backlog - maxBacklogSamples
        if excess > 0 {
            fifoStart += excess
        }
        if fifoStart > maxBacklogSamples {
            fifo.removeFirst(fifoStart)
            fifoStart = 0
        }
    }

    public mutating func mix(mic: [Float]) -> [Float] {
        var out = [Float](repeating: 0, count: mic.count)
        for i in 0..<mic.count {
            let system: Float = fifoStart < fifo.count ? fifo[fifoStart] : 0
            if fifoStart < fifo.count { fifoStart += 1 }
            out[i] = Self.softClip(micGain * mic[i] + systemGain * system)
        }
        if fifoStart > maxBacklogSamples {
            fifo.removeFirst(fifoStart)
            fifoStart = 0
        }
        return out
    }

    /// Everything the system side has delivered, for while no mic drives the
    /// clock.
    public mutating func drainSystem() -> [Float] {
        mix(mic: [Float](repeating: 0, count: backlog))
    }

    /// tanh soft-clip: bounded to (-1, 1), ~linear for normal speech levels.
    public static func softClip(_ x: Float) -> Float {
        tanhf(x)
    }
}

/// Owns the capture sources for one recording and exposes the single mixed
/// 16 kHz mono stream the pipeline ingests. When the mic is
/// on and system-audio capture can't start (permission denied, pre-14.4
/// macOS), capture degrades to mic-only and the failure is surfaced for the
/// UI banner; with no mic to fall back on, the failure throws.
public final class MixedCapture: @unchecked Sendable {
    /// Which sources feed the recording. Each is independent;
    /// at least one must be enabled.
    public struct Config: Sendable, Equatable {
        public var micEnabled: Bool
        /// Specific input device UID; nil follows the system default, and so
        /// does a device that isn't connected.
        public var micDeviceUID: String?
        public var systemAudioEnabled: Bool

        public init(
            micEnabled: Bool = true, micDeviceUID: String? = nil,
            systemAudioEnabled: Bool = true
        ) {
            self.micEnabled = micEnabled
            self.micDeviceUID = micDeviceUID
            self.systemAudioEnabled = systemAudioEnabled
        }
    }

    public enum Source: Sendable {
        case microphone
        case systemAudio
    }

    /// Why system audio is off even though it was requested.
    public private(set) var systemAudioFailure: String?

    /// Mixer state shared by the mic and system consumer tasks.
    private let mixer: OSAllocatedUnfairLock<AudioMixer>
    private var mic: ContinuousCapture?
    private var system: ContinuousCapture?

    private let micTiming: ContinuousCapture.Timing
    private let systemTiming: ContinuousCapture.Timing
    private let makeMicCapture: @Sendable (_ deviceUID: String?) -> any CaptureSource
    private let makeSystemCapture: @Sendable () throws -> any CaptureSource

    public convenience init() {
        self.init(
            // A working mic delivers all the time, even in a silent room.
            micTiming: .init(stallTimeout: .seconds(3)),
            systemTiming: .init(),
            makeMicCapture: { uid in
                let connected = uid.map { AudioInputDevices.deviceID(forUID: $0) != nil } ?? false
                return MicCapture(deviceUID: connected ? uid : nil)
            },
            makeSystemCapture: {
                guard #available(macOS 14.4, *) else {
                    throw MixedCaptureError.systemAudioUnsupported
                }
                return SystemAudioCapture()
            })
    }

    /// For tests, which bring their own sources.
    init(
        micTiming: ContinuousCapture.Timing, systemTiming: ContinuousCapture.Timing,
        makeMicCapture: @escaping @Sendable (_ deviceUID: String?) -> any CaptureSource,
        makeSystemCapture: @escaping @Sendable () throws -> any CaptureSource
    ) {
        mixer = OSAllocatedUnfairLock(initialState: AudioMixer())
        self.micTiming = micTiming
        self.systemTiming = systemTiming
        self.makeMicCapture = makeMicCapture
        self.makeSystemCapture = makeSystemCapture
    }

    public enum MixedCaptureError: Error {
        /// System-audio capture needs macOS 14.4+.
        case systemAudioUnsupported
        /// Config had every source disabled — nothing to record.
        case noSourcesEnabled
    }

    /// Starts capture and returns the mixed stream. Failure of the only
    /// enabled source throws; system-audio failure with the mic on degrades
    /// to mic-only (check `systemAudioFailure`). A source that drops out
    /// later is reopened, and `onInterruption` tells when one is out (true)
    /// and back (false).
    public func start(
        config: Config, onInterruption: @escaping @Sendable (Source, Bool) -> Void = { _, _ in }
    ) throws -> AsyncStream<[Float]> {
        guard config.micEnabled || config.systemAudioEnabled else {
            throw MixedCaptureError.noSourcesEnabled
        }
        let system = ContinuousCapture(
            timing: systemTiming, makeSource: makeSystemCapture,
            onInterruption: { onInterruption(.systemAudio, $0) })
        guard config.micEnabled else {
            // System-only: nothing to degrade to, so failure is the
            // caller's problem.
            let stream = try system.start()
            self.system = system
            return stream
        }

        let mic = ContinuousCapture(
            timing: micTiming,
            makeSource: { [makeMicCapture] in makeMicCapture(config.micDeviceUID) },
            onInterruption: { onInterruption(.microphone, $0) })
        let micStream = try mic.start()
        self.mic = mic
        guard config.systemAudioEnabled else { return micStream }

        let systemStream: AsyncStream<[Float]>
        do {
            systemStream = try system.start()
            self.system = system
        } catch {
            Log.recording.warning("system audio failed to start: \(error)")
            systemAudioFailure = failureMessage(for: error)
            return micStream
        }

        let (mixed, continuation) = AsyncStream.makeStream(of: [Float].self)
        Task { [mixer] in
            for await batch in systemStream {
                // The mic is the clock. While it is out, the others in the
                // meeting are still worth recording.
                let unclocked = mixer.withLock { mixer in
                    mixer.pushSystem(batch)
                    return mic.isInterrupted ? mixer.drainSystem() : []
                }
                if !unclocked.isEmpty { continuation.yield(unclocked) }
            }
        }
        Task { [mixer] in
            for await batch in micStream {
                continuation.yield(mixer.withLock { $0.mix(mic: batch) })
            }
            continuation.finish()
        }
        return mixed
    }

    /// Stops both sources; the mixed stream finishes after delivering
    /// everything already captured (the pipeline drains before stopping).
    public func stop() {
        mic?.stop()
        mic = nil
        system?.stop()
        system = nil
    }

    /// Banner copy by actual failure, not a one-size guess. The full
    /// error is logged where this is called.
    private func failureMessage(for error: any Error) -> String {
        if case MixedCaptureError.systemAudioUnsupported = error {
            return "System audio needs macOS 14.4 or later. Recording the mic only."
        }
        // Tap creation refusal is the shape a TCC denial takes.
        if #available(macOS 14.4, *),
            case SystemAudioCapture.CaptureError.tapCreationFailed = error
        {
            return "System audio permission denied. Recording the mic only."
        }
        return "System audio unavailable. Recording the mic only."
    }
}
