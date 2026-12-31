import Foundation
import Testing

@testable import SimbiUI

@Suite("FileFollower")
@MainActor
struct FileFollowerTests {
    private final class Reads: @unchecked Sendable {
        private let lock = NSLock()
        private var value = 0
        func add() { lock.withLock { value += 1 } }
        var count: Int { lock.withLock { value } }
    }

    @Test("reads only when the file changed")
    func skipsUnchangedFile() async throws {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-follower-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: url) }
        try Data("one".utf8).write(to: url)
        let reads = Reads()
        var latest: String?
        let follower = FileFollower(
            url: url,
            read: { url -> String? in
                reads.add()
                return try? String(contentsOf: url, encoding: .utf8)
            },
            apply: { latest = $0 })

        follower.refresh()
        try await eventually { latest == "one" }
        for _ in 0..<5 { follower.refresh() }
        try await Task.sleep(for: .milliseconds(50))
        #expect(reads.count == 1)

        try Data("three".utf8).write(to: url)
        follower.refresh()
        try await eventually { latest == "three" }

        try FileManager.default.removeItem(at: url)
        follower.refresh()
        try await eventually { latest == nil }
    }

    @Test("a change made during a read is not missed")
    func changeDuringRead() async throws {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-follower-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: url) }
        try Data("one".utf8).write(to: url)
        var latest: String?
        let follower = FileFollower(
            url: url,
            read: { url -> String? in
                let text = try? String(contentsOf: url, encoding: .utf8)
                usleep(50_000)
                return text
            },
            apply: { latest = $0 })
        follower.refresh()
        try await Task.sleep(for: .milliseconds(20))
        try Data("second".utf8).write(to: url)
        follower.refresh()  // the watcher's event, while the read is running
        try await eventually { latest == "second" }
    }
}
