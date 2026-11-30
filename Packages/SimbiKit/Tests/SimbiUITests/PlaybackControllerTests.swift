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

    /// A duration measurer the test releases by hand, one measurement at
    /// a time in request order, to prove the controller never waits on a
    /// measurement inline and drops results for a replaced file.
    private final class DurationGate: @unchecked Sendable {
        private let lock = NSLock()
        private var pending: [CheckedContinuation<TimeInterval, Never>] = []

        var measure: @Sendable (URL) async -> TimeInterval {
            { [self] _ in
                await withCheckedContinuation { continuation in
                    lock.withLock { pending.append(continuation) }
                }
            }
        }

        var pendingCount: Int { lock.withLock { pending.count } }

        /// Resolves the oldest outstanding measurement.
        func release(_ value: TimeInterval) {
            let next = lock.withLock { pending.isEmpty ? nil : pending.removeFirst() }
            next?.resume(returning: value)
        }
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

        try await waitUntil { gate.pendingCount == 1 }
        gate.release(42)
        try await waitUntil { controller.durationKnown }
        #expect(controller.duration == 42)
    }

    @Test("a replaced file is re-measured and the old measurement is dropped")
    @MainActor
    func replacedFileIsRemeasuredAndStaleResultDropped() async throws {
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let audio = NoteLayout.audioURL(noteFolder: folder)
        try Data("x".utf8).write(to: audio)
        let gate = DurationGate()
        let controller = PlaybackController(noteFolderURL: folder, measureDuration: gate.measure)
        controller.refreshDuration()
        try await waitUntil { gate.pendingCount == 1 }

        // Recording stop / import: the file changes after the bar appeared.
        try Data("yy".utf8).write(to: audio)
        controller.refreshFileState()
        try await waitUntil { gate.pendingCount == 2 }
        gate.release(42)
        gate.release(7)
        try await waitUntil { controller.durationKnown }

        #expect(controller.duration == 7)
    }

    @Test("a hidden player bar stops re-measuring on file changes")
    @MainActor
    func hiddenBarStopsRemeasuring() async throws {
        let folder = try makeFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let audio = NoteLayout.audioURL(noteFolder: folder)
        try Data("x".utf8).write(to: audio)
        let gate = DurationGate()
        let controller = PlaybackController(noteFolderURL: folder, measureDuration: gate.measure)
        controller.refreshDuration()
        try await waitUntil { gate.pendingCount == 1 }
        gate.release(5)
        try await waitUntil { controller.durationKnown }

        // Recording hides the bar; the growing file must not be re-indexed
        // on every watcher tick.
        controller.stopRefreshingDuration()
        try Data("yy".utf8).write(to: audio)
        controller.refreshFileState()
        try await Task.sleep(for: .milliseconds(50))

        #expect(gate.pendingCount == 0)
        #expect(!controller.durationKnown)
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
