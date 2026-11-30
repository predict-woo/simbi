import Foundation
import SimbiAudio
import SimbiKit
import Testing

@testable import SimbiUI

@Suite("PlaybackController live file")
struct PlaybackControllerTests {
    @Test("audio availability follows external creation and deletion")
    @MainActor
    func followsAudioFile() throws {
        let folder = FileManager.default.temporaryDirectory
            .appending(path: "simbi-playback-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let audio = NoteLayout.audioURL(noteFolder: folder)
        let controller = PlaybackController(noteFolderURL: folder)
        #expect(!controller.hasAudio)

        try Data().write(to: audio)
        controller.refreshFileState()
        #expect(controller.hasAudio)

        try FileManager.default.removeItem(at: audio)
        controller.refreshFileState()
        #expect(!controller.hasAudio)
    }

    /// A duration measurer the test releases by hand, to prove the
    /// controller never waits on the measurement inline.
    private final class DurationGate: @unchecked Sendable {
        private let stream: AsyncStream<TimeInterval>
        private let continuation: AsyncStream<TimeInterval>.Continuation

        init() {
            (stream, continuation) = AsyncStream.makeStream()
        }

        var measure: @Sendable (URL) async -> TimeInterval {
            { [stream] _ in
                for await value in stream { return value }
                return 0
            }
        }

        func release(_ value: TimeInterval) { continuation.yield(value) }
    }

    @MainActor
    private func waitUntil(_ condition: () -> Bool) async throws {
        for _ in 0..<200 where !condition() {
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    private func makeFolder() throws -> URL {
        let folder = FileManager.default.temporaryDirectory
            .appending(path: "simbi-playback-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder
    }

    @Test("refreshing the duration never waits on the measurement")
    @MainActor
    func refreshDurationReturnsWithoutWaitingForTheMeasurement() async throws {
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        try Data("x".utf8).write(to: NoteLayout.audioURL(noteFolder: folder))
        let gate = DurationGate()
        let controller = PlaybackController(noteFolderURL: folder, measureDuration: gate.measure)

        controller.refreshDuration()
        #expect(!controller.durationKnown)
        #expect(controller.duration == 0)

        gate.release(42)
        try await waitUntil { controller.durationKnown }
        #expect(controller.duration == 42)
    }

    @Test("a duration measured for a replaced file is discarded")
    @MainActor
    func staleDurationIsDiscarded() async throws {
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let audio = NoteLayout.audioURL(noteFolder: folder)
        try Data("x".utf8).write(to: audio)
        let gate = DurationGate()
        let controller = PlaybackController(noteFolderURL: folder, measureDuration: gate.measure)

        controller.refreshDuration()
        try Data("yy".utf8).write(to: audio)
        controller.refreshFileState()
        gate.release(42)
        try await Task.sleep(for: .milliseconds(100))

        #expect(!controller.durationKnown)
        #expect(controller.duration == 0)
    }

    @Test("the real measurer reads the WebM's length")
    @MainActor
    func realDurationIsMeasuredFromTheWebM() async throws {
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let encoder = try OpusWebMEncoder(
            fileURL: NoteLayout.audioURL(noteFolder: folder), mode: .create)
        try encoder.append(
            samples: [Float](repeating: 0, count: Int(OpusWebMFormat.sampleRate) * 3))
        try encoder.finish()
        let controller = PlaybackController(noteFolderURL: folder)

        controller.refreshDuration()
        try await waitUntil { controller.durationKnown }

        #expect(abs(controller.duration - 3.0) < 0.05)
    }
}
