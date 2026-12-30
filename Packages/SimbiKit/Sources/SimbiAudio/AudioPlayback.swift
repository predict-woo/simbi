// @preconcurrency: scheduling closures capture AVAudio types that AVFAudio
// doesn't mark Sendable.
@preconcurrency import AVFoundation
import Foundation
import SimbiKit

public enum AudioPlaybackError: Error, Equatable {
    /// The 16 kHz mono pipeline format failed to construct — an
    /// environment problem, not a file problem (mirrors the capture
    /// classes' `converterUnavailable`).
    case pipelineFormatUnavailable
}

/// Plays one version of a note's `audio.webm`. AVFoundation can't read
/// WebM, so this is our own small path: cluster-index seek + libopus decode
/// → PCM buffers scheduled on an `AVAudioPlayerNode` with bounded
/// lookahead (a long recording never sits in memory whole).
///
/// `play` and `stop` belong to one thread, the owner's; only they touch the
/// engine. The file is read on `decodeQueue`.
public final class AudioPlayback: @unchecked Sendable {
    public let duration: TimeInterval
    /// Playback stopped by itself: the file ended, or the output device went
    /// away. Called on any thread; the owner then calls `stop()`.
    public var onEnded: (@Sendable () -> Void)?

    /// Not private: a test stops it, the way a device change does.
    let engine = AVAudioEngine()
    private let node = AVAudioPlayerNode()
    private let format: AVAudioFormat
    private var configurationObserver: (any NSObjectProtocol)?

    private let decoder: OpusWebMDecoder
    /// One run at a time: the decoder is not safe to share between two.
    private let decodeQueue = DispatchQueue(label: "simbi.playback", qos: .userInitiated)
    /// ~1 s of audio per scheduled buffer, at most 4 in flight.
    private static let chunkSamples = Int(OpusWebMFormat.sampleRate)
    private static let lookahead = 4

    private struct State {
        var isPlaying = false
        /// Counts the calls to `play` and `stop`: what an earlier one left
        /// running notices that it is no longer wanted.
        var run = 0
        var startOffset: TimeInterval = 0
        var position: TimeInterval = 0
        var buffersInFlight = 0
        var decodedToEnd = false
    }
    private var state = State()
    /// Guards `state`, and wakes the decoder when a buffer has been played.
    private let condition = NSCondition()

    /// Indexes the whole file, which takes hundreds of milliseconds for a
    /// long recording. Not for the main thread.
    public init(fileURL: URL, manualRenderingForTest: Bool = false) throws {
        guard let format = AudioResampling.pipelineFormat
        else { throw AudioPlaybackError.pipelineFormatUnavailable }
        self.format = format
        decoder = try OpusWebMDecoder(fileURL: fileURL)
        duration = TimeInterval(decoder.endMilliseconds) / 1000
        engine.attach(node)
        engine.connect(node, to: engine.mainMixerNode, format: format)
        if manualRenderingForTest {
            try engine.enableManualRenderingMode(
                .offline, format: format, maximumFrameCount: 4096)
        }
        // The engine stops itself when the output device changes. Playback
        // stays stopped then: unplugged headphones must not move a meeting
        // to the speakers.
        configurationObserver = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil
        ) { [weak self] _ in
            guard let self, !engine.isRunning else { return }
            outputDeviceChanged()
        }
    }

    deinit {
        if let configurationObserver {
            NotificationCenter.default.removeObserver(configurationObserver)
        }
    }

    public var isPlaying: Bool {
        condition.withLock { state.isPlaying }
    }

    /// Current timeline position, from the player's render clock. Keeps its
    /// last value once playback has stopped.
    public var position: TimeInterval {
        // Until something was rendered the node's time is invalid, and
        // converting an invalid one raises an exception.
        let nodeTime = node.lastRenderTime.flatMap { $0.isSampleTimeValid ? $0 : nil }
        let playerTime = nodeTime.flatMap(node.playerTime(forNodeTime:))
        return condition.withLock {
            if state.isPlaying, let playerTime {
                state.position =
                    state.startOffset + Double(playerTime.sampleTime) / playerTime.sampleRate
            }
            return state.position
        }
    }

    /// Starts (or restarts) playback at `time`. Decoding runs ahead by a few
    /// buffers. Cluster granularity is 5 s, so leading samples up to `time`
    /// are skipped for a precise seek.
    public func play(from time: TimeInterval) throws {
        stop()
        try engine.start()
        let run = condition.withLock {
            state.isPlaying = true
            state.startOffset = time
            state.position = time
            state.buffersInFlight = 0
            state.decodedToEnd = false
            return state.run
        }
        node.play()
        decodeQueue.async { self.feed(from: time, run: run) }
    }

    /// Stops playback immediately (no `onEnded`). Safe when idle.
    public func stop() {
        condition.withLock {
            state.run += 1
            state.isPlaying = false
            condition.broadcast()
        }
        // Also when the engine has already stopped itself: the node would
        // keep its old buffers and ignore the next `play()`.
        node.stop()
        engine.stop()
    }

    /// Decodes from `time` to the end of the file, as fast as it is played.
    private func feed(from time: TimeInterval, run: Int) {
        do {
            let packets = try decoder.packets(from: time)
            while isCurrent(run), let chunk = try packets.next(maxSamples: Self.chunkSamples) {
                let early = Int((time - chunk.startTime) * Double(OpusWebMFormat.sampleRate))
                let samples = chunk.samples.dropFirst(max(0, early))
                if !samples.isEmpty { schedule(samples, run: run) }
            }
        } catch {
            Log.recording.error("playback stopped at unreadable audio: \(error)")
        }
        let isPlayedOut = condition.withLock {
            guard state.run == run else { return false }
            state.decodedToEnd = true
            return state.buffersInFlight == 0
        }
        if isPlayedOut { reachedEnd() }
    }

    private func isCurrent(_ run: Int) -> Bool {
        condition.withLock { state.run == run }
    }

    /// Hands `samples` to the player, waiting first while enough is queued.
    private func schedule(_ samples: ArraySlice<Float>, run: Int) {
        guard
            let buffer = AVAudioPCMBuffer(
                pcmFormat: format, frameCapacity: AVAudioFrameCount(samples.count))
        else { return }
        samples.withUnsafeBufferPointer { source in
            buffer.floatChannelData![0].update(from: source.baseAddress!, count: samples.count)
        }
        buffer.frameLength = AVAudioFrameCount(samples.count)

        let isWanted = condition.withLock {
            while state.run == run, state.buffersInFlight >= Self.lookahead {
                condition.wait()
            }
            guard state.run == run else { return false }
            state.buffersInFlight += 1
            return true
        }
        guard isWanted else { return }
        node.scheduleBuffer(buffer, completionCallbackType: .dataPlayedBack) { [weak self] _ in
            self?.bufferPlayed(run: run)
        }
    }

    private func bufferPlayed(run: Int) {
        let isPlayedOut = condition.withLock {
            guard state.run == run else { return false }
            state.buffersInFlight -= 1
            condition.signal()
            return state.decodedToEnd && state.buffersInFlight == 0
        }
        if isPlayedOut { reachedEnd() }
    }

    private func reachedEnd() {
        condition.withLock {
            state.isPlaying = false
            state.position = duration
        }
        onEnded?()
    }

    private func outputDeviceChanged() {
        let wasPlaying = condition.withLock {
            defer { state.isPlaying = false }
            return state.isPlaying
        }
        if wasPlaying { onEnded?() }
    }

    /// Test hook: pulls rendered audio in manual-rendering mode.
    public func renderForTest(frames: AVAudioFrameCount) throws -> AVAudioPCMBuffer? {
        guard
            let buffer = AVAudioPCMBuffer(
                pcmFormat: engine.manualRenderingFormat, frameCapacity: frames)
        else { return nil }
        let status = try engine.renderOffline(frames, to: buffer)
        return status == .success ? buffer : nil
    }
}
