import Foundation
import Testing

@testable import SimbiAudio

@Suite("SpeechModelPool errors")
struct SpeechModelPoolTests {
    @Test("a model that can't be downloaded fails checkout with a readable download error")
    func downloadFailure() async throws {
        let base = FileManager.default.temporaryDirectory.appending(path: "pool-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: base) }
        let store = NemotronModelStore(
            root: base.appending(path: "Models"), remoteRoot: base.appending(path: "missing-mirror"),
            installName: "Model-rev1",
            manifest: [.init(path: "config.json", size: 2, sha256: String(repeating: "0", count: 64))],
            retryBackoff: [])
        let pool = SpeechModelPool(store: store)
        do {
            _ = try await pool.checkOutDiarizer()
            Issue.record("checkout should fail without a model")
        } catch let error as SpeechModelError {
            guard case .downloadFailed = error else {
                Issue.record("expected downloadFailed, got \(String(reflecting: error))")
                return
            }
            #expect(error.localizedDescription.hasPrefix("Couldn't download the speaker model"))
            #expect(!error.localizedDescription.contains("Domain="))
        }
    }
}
