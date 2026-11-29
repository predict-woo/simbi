import CryptoKit
import Foundation
import Testing

@testable import SimbiAudio

/// The store against a local `file://` mirror: no network, tiny files.
@Suite("NemotronModelStore")
struct NemotronModelStoreTests {
    private struct Fixture {
        let base: URL
        let mirror: URL
        let root: URL
        let manifest: [NemotronModelStore.File]

        func store(
            manifest: [NemotronModelStore.File]? = nil, installName: String = "Model-rev2"
        )
            -> NemotronModelStore
        {
            NemotronModelStore(
                root: root, remoteRoot: mirror, installName: installName,
                manifest: manifest ?? self.manifest, retryBackoff: [])
        }
    }

    private static let contents: [String: Data] = [
        "config.json": Data(#"{"num_speakers": 8}"#.utf8),
        "Encoder.mlmodelc/weights/weight.bin": Data((0..<4096).map { UInt8($0 % 251) }),
        "Encoder.mlmodelc/model.mil": Data("program(1.0)".utf8),
    ]

    /// The models folder's entries, minus the install lock (which persists by
    /// design: closing it releases the lock).
    private func installedNames(_ root: URL) throws -> [String] {
        try FileManager.default.contentsOfDirectory(atPath: root.path).filter { $0 != ".install.lock" }.sorted()
    }

    private func makeFixture() throws -> Fixture {
        let base = FileManager.default.temporaryDirectory
            .appending(path: "model-store-\(UUID().uuidString)")
        let mirror = base.appending(path: "mirror")
        var manifest: [NemotronModelStore.File] = []
        for (path, data) in Self.contents.sorted(by: { $0.key < $1.key }) {
            let url = mirror.appending(path: path)
            try FileManager.default.createDirectory(
                at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try data.write(to: url)
            let digest = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
            manifest.append(.init(path: path, size: Int64(data.count), sha256: digest))
        }
        return Fixture(base: base, mirror: mirror, root: base.appending(path: "Models"), manifest: manifest)
    }

    @Test("downloads, verifies and installs every file, then reports installed")
    func installs() async throws {
        let fixture = try makeFixture()
        defer { try? FileManager.default.removeItem(at: fixture.base) }
        let store = fixture.store()
        #expect(!store.isInstalled)

        let fractions = Fractions()
        let url = try await store.ensureInstalled { fraction, _ in fractions.append(fraction) }
        #expect(url == fixture.root.appending(path: "Model-rev2"))
        #expect(store.isInstalled)
        for (path, data) in Self.contents {
            #expect(try Data(contentsOf: url.appending(path: path)) == data)
        }
        #expect(fractions.values.last == 1)
        #expect(fractions.values == fractions.values.sorted())
        // Only the install is left: no staging folders.
        #expect(try installedNames(fixture.root) == ["Model-rev2"])
        // Installed: a second call does no work.
        #expect(try await store.ensureInstalled() == url)
    }

    @Test("a checksum mismatch fails the install and leaves nothing behind")
    func rejectsCorruptFile() async throws {
        let fixture = try makeFixture()
        defer { try? FileManager.default.removeItem(at: fixture.base) }
        var manifest = fixture.manifest
        let bad = manifest[0]
        manifest[0] = .init(path: bad.path, size: bad.size, sha256: String(repeating: "0", count: 64))
        let store = fixture.store(manifest: manifest)

        await #expect(throws: NemotronModelStoreError.self) { try await store.ensureInstalled() }
        #expect(!store.isInstalled)
        #expect(try installedNames(fixture.root).isEmpty)
    }

    @Test("a missing remote file fails the install")
    func missingRemoteFile() async throws {
        let fixture = try makeFixture()
        defer { try? FileManager.default.removeItem(at: fixture.base) }
        var manifest = fixture.manifest
        manifest.append(.init(path: "absent.f32", size: 4, sha256: String(repeating: "0", count: 64)))
        let store = fixture.store(manifest: manifest)

        await #expect(throws: (any Error).self) { try await store.ensureInstalled() }
        #expect(!store.isInstalled)
    }

    @Test("a truncated file makes the install invalid, and the next call repairs it")
    func repairsTruncatedInstall() async throws {
        let fixture = try makeFixture()
        defer { try? FileManager.default.removeItem(at: fixture.base) }
        let store = fixture.store()
        let url = try await store.ensureInstalled()
        try Data([1, 2, 3]).write(to: url.appending(path: "Encoder.mlmodelc/weights/weight.bin"))
        #expect(!store.isInstalled)

        _ = try await store.ensureInstalled()
        #expect(store.isInstalled)
        #expect(
            try Data(contentsOf: url.appending(path: "Encoder.mlmodelc/weights/weight.bin"))
                == Self.contents["Encoder.mlmodelc/weights/weight.bin"])
    }

    @Test("other revisions are removed only once unused for 30 days; abandoned staging always")
    func removesUnusedRevisions() async throws {
        let fixture = try makeFixture()
        defer { try? FileManager.default.removeItem(at: fixture.base) }
        let fm = FileManager.default
        // An old revision in recent use (another app version beside this
        // one), and one untouched for 31 days.
        _ = try await fixture.store(installName: "Model-recent").ensureInstalled()
        _ = try await fixture.store(installName: "Model-stale").ensureInstalled()
        try fm.setAttributes(
            [.modificationDate: Date().addingTimeInterval(-31 * 24 * 60 * 60)],
            ofItemAtPath: fixture.root.appending(path: "Model-stale/.simbi-verified").path)
        try fm.createDirectory(
            at: fixture.root.appending(path: ".staging-abandoned"), withIntermediateDirectories: true)
        try fm.createDirectory(at: fixture.root.appending(path: "Other-rev1"), withIntermediateDirectories: true)

        _ = try await fixture.store(installName: "Model-rev2").ensureInstalled()
        let names = try installedNames(fixture.root)
        #expect(names == ["Model-recent", "Model-rev2", "Other-rev1"])
    }

    @Test("two stores installing into one folder at once serialize on the lock")
    func concurrentInstallsSerialize() async throws {
        let fixture = try makeFixture()
        defer { try? FileManager.default.removeItem(at: fixture.base) }
        // Separate instances stand in for separate processes: only the file
        // lock coordinates them.
        let first = fixture.store()
        let second = fixture.store()
        async let a = first.ensureInstalled()
        async let b = second.ensureInstalled()
        let (urlA, urlB) = try await (a, b)
        #expect(urlA == urlB)
        #expect(first.isInstalled && second.isInstalled)
        for (path, data) in Self.contents {
            #expect(try Data(contentsOf: urlA.appending(path: path)) == data)
        }
        let leftovers = try FileManager.default.contentsOfDirectory(atPath: fixture.root.path)
            .filter { $0.hasPrefix(".staging-") }
        #expect(leftovers.isEmpty)
    }

    @Test("the pinned manifest covers the bundle the runtime reads")
    func pinnedManifest() {
        let paths = Set(NemotronModelStore.manifest.map(\.path))
        for required in [
            "config.json", "window.f32", "mel_filters.f32", "stacking_weight.f32", "silence_embeds.f32",
            "Encoder.mlmodelc/model.mil", "Encoder.mlmodelc/coremldata.bin",
            "Encoder.mlmodelc/weights/weight.bin",
        ] {
            #expect(paths.contains(required))
        }
        #expect(NemotronModelStore.manifest.allSatisfy { $0.sha256.count == 64 && $0.size > 0 })
        #expect(NemotronModelStore.remoteRoot.absoluteString.contains(String(NemotronModelStore.installName.suffix(8))))
    }
}

/// Thread-safe collector for progress callbacks.
private final class Fractions: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: [Double] = []

    func append(_ value: Double) { lock.withLock { stored.append(value) } }
    var values: [Double] { lock.withLock { stored } }
}
