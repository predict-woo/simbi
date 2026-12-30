import Foundation
import Testing

@testable import SimbiUI

@Suite("PerNoteRegistry")
@MainActor
struct PerNoteRegistryTests {
    private let root = URL(filePath: "/tmp/simbi-registry", directoryHint: .isDirectory)

    @Test("a folder's instances are its own and those below it, not its neighbours'")
    func scoping() {
        let registry = PerNoteRegistry<String>()
        for name in ["Work", "Work/A", "Work/B/C", "Work 2", "Home"] {
            _ = registry.value(for: root.appending(path: name)) { $0.lastPathComponent }
        }
        #expect(registry.all(in: root.appending(path: "Work")).sorted() == ["A", "C", "Work"])
        #expect(registry.removeAll(in: root.appending(path: "Work/A")) == ["A"])
        #expect(registry[root.appending(path: "Work/A")] == nil)
        #expect(registry.all.count == 4)
    }

    @Test("a trailing slash makes no difference")
    func trailingSlash() {
        let registry = PerNoteRegistry<Int>()
        _ = registry.value(for: root.appending(path: "A", directoryHint: .isDirectory)) { _ in 1 }
        #expect(registry.all(in: root.appending(path: "A", directoryHint: .notDirectory)) == [1])
    }
}
