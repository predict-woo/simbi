import Foundation
import Testing

@testable import SimbiAudio

/// Hands out scripted sources and remembers them, so a test can play the
/// hardware: deliver sound, go silent, drop out. Nothing is ever audible.
private final class FakeDevice: @unchecked Sendable {
    struct Gone: Error {}

    final class Source: CaptureSource, @unchecked Sendable {
        private let device: FakeDevice
        private var continuation: AsyncStream<[Float]>.Continuation?

        init(device: FakeDevice) { self.device = device }

        func start() throws -> AsyncStream<[Float]> {
            guard device.connected else { throw Gone() }
            let (stream, continuation) = AsyncStream.makeStream(of: [Float].self)
            self.continuation = continuation
            device.opened(self)
            return stream
        }

        func stop() { continuation?.finish() }
        func deliver(_ samples: [Float]) { continuation?.yield(samples) }
    }

    private let lock = NSLock()
    private var isConnected = true
    private var sources: [Source] = []

    var connected: Bool {
        get { lock.withLock { isConnected } }
        set { lock.withLock { isConnected = newValue } }
    }
    var openCount: Int { lock.withLock { sources.count } }
    var current: Source? { lock.withLock { sources.last } }

    fileprivate func opened(_ source: Source) { lock.withLock { sources.append(source) } }
    func makeSource() -> any CaptureSource { Source(device: self) }

    func waitUntilOpened(_ count: Int) async throws {
        try await eventually { self.openCount >= count }
    }
}

private final class Interruptions: @unchecked Sendable {
    private let lock = NSLock()
    private var log: [Bool] = []
    func add(_ value: Bool) { lock.withLock { log.append(value) } }
    var all: [Bool] { lock.withLock { log } }
}

private func eventually(
    sourceLocation: SourceLocation = #_sourceLocation, _ condition: () async -> Bool
) async throws {
    let deadline = ContinuousClock.now.advanced(by: .seconds(10))
    while await !condition() {
        guard ContinuousClock.now < deadline else {
            Issue.record("timed out waiting", sourceLocation: sourceLocation)
            return
        }
        try await Task.sleep(for: .milliseconds(5))
    }
}

@Suite("ContinuousCapture")
struct ContinuousCaptureTests {
    private static let quick = ContinuousCapture.Timing(reopenDelay: .milliseconds(5))

    @Test("a device change continues in the same stream with a new source")
    func deviceChange() async throws {
        let device = FakeDevice()
        let capture = ContinuousCapture(timing: Self.quick, makeSource: device.makeSource)
        var batches = try capture.start().makeAsyncIterator()
        device.current?.deliver([1])
        #expect(await batches.next() == [1])

        device.current?.stop()  // what a source does when its device changes
        try await device.waitUntilOpened(2)
        device.current?.deliver([2])
        #expect(await batches.next() == [2])

        capture.stop()
        #expect(await batches.next() == nil)
    }

    @Test("a device that is gone is retried until it is back, and both are reported")
    func deviceGone() async throws {
        let device = FakeDevice()
        let interruptions = Interruptions()
        let capture = ContinuousCapture(
            timing: Self.quick, makeSource: device.makeSource, onInterruption: interruptions.add)
        var batches = try capture.start().makeAsyncIterator()
        device.connected = false
        device.current?.stop()
        try await eventually { capture.isInterrupted }

        device.connected = true
        try await device.waitUntilOpened(2)
        device.current?.deliver([3])
        #expect(await batches.next() == [3])
        #expect(interruptions.all == [true, false])
        capture.stop()
    }

    @Test("a source that goes silent without a word is replaced")
    func stall() async throws {
        let device = FakeDevice()
        let capture = ContinuousCapture(
            timing: .init(reopenDelay: .milliseconds(5), stallTimeout: .milliseconds(80)),
            makeSource: device.makeSource)
        var batches = try capture.start().makeAsyncIterator()
        try await device.waitUntilOpened(2)
        #expect(capture.isInterrupted)
        device.current?.deliver([4])
        #expect(await batches.next() == [4])
        #expect(!capture.isInterrupted)
        capture.stop()
    }

    @Test("stopping while the device is gone still ends the stream")
    func stopWhileGone() async throws {
        let device = FakeDevice()
        let capture = ContinuousCapture(timing: Self.quick, makeSource: device.makeSource)
        var batches = try capture.start().makeAsyncIterator()
        device.connected = false
        device.current?.stop()
        try await eventually { capture.isInterrupted }
        capture.stop()
        #expect(await batches.next() == nil)
    }

    @Test("a source that can't be opened at the start fails the start")
    func failedStart() {
        let device = FakeDevice()
        device.connected = false
        let capture = ContinuousCapture(timing: Self.quick, makeSource: device.makeSource)
        #expect(throws: FakeDevice.Gone.self) { try capture.start() }
    }
}

@Suite("MixedCapture")
struct MixedCaptureTests {
    private func capture(mic: FakeDevice, system: FakeDevice) -> MixedCapture {
        let quick = ContinuousCapture.Timing(reopenDelay: .milliseconds(5))
        return MixedCapture(
            micTiming: quick, systemTiming: quick,
            makeMicCapture: { _ in mic.makeSource() }, makeSystemCapture: { system.makeSource() })
    }

    @Test("system-only config streams the system source without the mic")
    func systemOnly() async throws {
        let mic = FakeDevice()
        let system = FakeDevice()
        let capture = capture(mic: mic, system: system)
        var stream = try capture.start(config: .init(micEnabled: false)).makeAsyncIterator()
        system.current?.deliver([0.1, 0.2])
        #expect(await stream.next() == [0.1, 0.2])
        #expect(mic.openCount == 0)
        capture.stop()
        #expect(await stream.next() == nil)
    }

    @Test("all sources disabled is refused")
    func noSources() {
        #expect(throws: MixedCapture.MixedCaptureError.self) {
            _ = try MixedCapture().start(
                config: .init(micEnabled: false, systemAudioEnabled: false))
        }
    }

    @Test("without system audio the recording goes on with the mic, and says so")
    func systemUnavailable() async throws {
        let mic = FakeDevice()
        let system = FakeDevice()
        system.connected = false
        let capture = capture(mic: mic, system: system)
        var stream = try capture.start(config: .init()).makeAsyncIterator()
        #expect(capture.systemAudioFailure != nil)
        mic.current?.deliver([0.5])
        #expect(await stream.next() == [0.5])
        capture.stop()
    }

    @Test("system audio is still recorded while the mic is out")
    func micOut() async throws {
        let mic = FakeDevice()
        let system = FakeDevice()
        let capture = capture(mic: mic, system: system)
        let interruptions = Interruptions()
        var stream = try capture.start(
            config: .init(), onInterruption: { interruptions.add($0 == .microphone && $1) }
        ).makeAsyncIterator()
        mic.connected = false
        mic.current?.stop()
        try await eventually { interruptions.all == [true] }

        system.current?.deliver([0.1, 0.2])
        let batch = try #require(await stream.next())
        #expect(batch.count == 2)
        #expect(abs(batch[1] - tanhf(0.2)) < 1e-6)

        // Once the mic is back it sets the pace again.
        mic.connected = true
        try await mic.waitUntilOpened(2)
        mic.current?.deliver([0.3])
        #expect(await stream.next()?.count == 1)
        capture.stop()
    }
}
