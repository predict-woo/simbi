import CryptoKit
import Foundation
import SimbiKit

/// The Nemotron-3-Diarization Neural Engine bundle on disk. Downloaded once
/// from Hugging Face at a pinned revision, every file verified (size and
/// SHA-256) and the whole bundle installed with one atomic rename, so a
/// partial or corrupt download is never mistaken for a model.
///
/// Lives in `~/Library/Application Support/Simbi/Models/`; the folder name
/// carries the revision, so a future bump installs side by side and then
/// removes the old one. macOS compiles the bundle for the Neural Engine on
/// first load and caches that per app and OS build.
final class NemotronModelStore: @unchecked Sendable {
    struct File: Sendable {
        /// Path inside the bundle (and under `remoteRoot`).
        let path: String
        let size: Int64
        let sha256: String
    }

    /// Download progress: fraction of all bytes, plus "file i of n".
    typealias Progress = @Sendable (_ fraction: Double, _ detail: String) -> Void

    static let shared = NemotronModelStore()

    static let defaultRoot = URL.applicationSupportDirectory.appending(path: "Simbi/Models")

    /// predict-woo/Nemotron-3-Diarization-CoreML at its 2026-11-26 revision.
    /// Bump the revision and the manifest together.
    static let revision = "593ff026dde36ceed0492a1cba7b34a9afbb68c5"
    static let remoteRoot = URL(
        string: "https://huggingface.co/predict-woo/Nemotron-3-Diarization-CoreML/resolve/"
            + revision + "/Nemotron3Diarization")!
    static let installName = "Nemotron3Diarization-" + revision.prefix(8)
    static let manifest: [File] = [
        File(
            path: "config.json", size: 846,
            sha256: "85a714e37e29347580892d2d341a755e38f6c3acfc96c5533eab4ebe4dbda5be"),
        File(
            path: "window.f32", size: 1600,
            sha256: "60820fd1cd49d913e42210fe5b879855393a43b14e83a2044d560585be3b04cb"),
        File(
            path: "silence_embeds.f32", size: 2048,
            sha256: "d4417b3c0eabdf7c47032fac2b5b5a7ee83d819a6ddda8fd8eaf74e2b5cc4ac7"),
        File(
            path: "mel_filters.f32", size: 131_584,
            sha256: "bce5ec5f194a5913f6508cee5a85512e7bad2352db8fc28f5c6ff75af8b09137"),
        File(
            path: "stacking_weight.f32", size: 2_097_152,
            sha256: "add02ccfa230d319e82b55a49e6e2b0ae3d01fb326621b10e04e5aa5dd03d651"),
        File(
            path: "Encoder.mlmodelc/coremldata.bin", size: 756,
            sha256: "bb30c94eae75c6e8b19c206ffa0e0e6d5c910f3ee61ebeb549e84a5f4c3da326"),
        File(
            path: "Encoder.mlmodelc/analytics/coremldata.bin", size: 243,
            sha256: "41c68e9076fb73b2a6916191402fd7f9831534f1e7ea9c29022d0273f3f55024"),
        File(
            path: "Encoder.mlmodelc/model.mil", size: 4_146_716,
            sha256: "501034a5d307f8f69239d8673156e054d748ca06c303ade14d87cdae143deef9"),
        File(
            path: "Encoder.mlmodelc/weights/weight.bin", size: 201_299_520,
            sha256: "669c1bb47e6b34b4c135b6f1f2ef450c7f5c4ceac7714634875b5e756d5100f9"),
    ]

    /// Written last into a verified install.
    static let verifiedMarker = ".simbi-verified"
    private static let stagingPrefix = ".staging-"

    let root: URL
    let remoteRoot: URL
    let installName: String
    let manifest: [File]
    /// Waits between the attempts of one file's download.
    let retryBackoff: [Duration]

    private let lock = NSLock()
    private var install: Task<URL, Error>?

    init(
        root: URL = NemotronModelStore.defaultRoot,
        remoteRoot: URL = NemotronModelStore.remoteRoot,
        installName: String = NemotronModelStore.installName,
        manifest: [File] = NemotronModelStore.manifest,
        retryBackoff: [Duration] = [.seconds(1), .seconds(4)]
    ) {
        self.root = root
        self.remoteRoot = remoteRoot
        self.installName = installName
        self.manifest = manifest
        self.retryBackoff = retryBackoff
    }

    var bundleURL: URL { root.appending(path: installName) }

    /// A verified install with every file at its expected size. Sizes only:
    /// contents were hashed when the install was made.
    var isInstalled: Bool {
        let fm = FileManager.default
        guard fm.fileExists(atPath: bundleURL.appending(path: Self.verifiedMarker).path) else { return false }
        return manifest.allSatisfy { file in
            let size = (try? fm.attributesOfItem(atPath: bundleURL.appending(path: file.path).path))?[.size]
            return (size as? NSNumber)?.int64Value == file.size
        }
    }

    /// The installed bundle's URL, downloading it first if needed. Concurrent
    /// callers share one install; only the first caller's `progress` reports.
    /// A failed install is not cached — the next call retries.
    func ensureInstalled(progress: Progress? = nil) async throws -> URL {
        if isInstalled { return bundleURL }
        let task: Task<URL, Error> = lock.withLock {
            if let install { return install }
            let task = Task { try await self.downloadAndInstall(progress: progress) }
            install = task
            return task
        }
        do {
            let url = try await task.value
            lock.withLock { if install == task { install = nil } }
            return url
        } catch {
            lock.withLock { if install == task { install = nil } }
            throw error
        }
    }

    private func downloadAndInstall(progress: Progress?) async throws -> URL {
        let fm = FileManager.default
        try fm.createDirectory(at: root, withIntermediateDirectories: true)
        removeLeftovers(keepingInstall: false)
        let staging = root.appending(path: Self.stagingPrefix + UUID().uuidString)
        defer { try? fm.removeItem(at: staging) }

        let totalBytes = manifest.reduce(Int64(0)) { $0 + $1.size }
        var doneBytes: Int64 = 0
        for (index, file) in manifest.enumerated() {
            let detail = "file \(index + 1) of \(manifest.count)"
            let base = doneBytes
            progress?(Double(base) / Double(totalBytes), detail)
            let destination = staging.appending(path: file.path)
            try fm.createDirectory(at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
            try await fetch(file, to: destination) { written in
                progress?(Double(base + min(written, file.size)) / Double(totalBytes), detail)
            }
            doneBytes += file.size
        }
        try Data().write(to: staging.appending(path: Self.verifiedMarker))
        if fm.fileExists(atPath: bundleURL.path) {
            try fm.removeItem(at: bundleURL)
        }
        try fm.moveItem(at: staging, to: bundleURL)
        progress?(1, "file \(manifest.count) of \(manifest.count)")
        removeLeftovers(keepingInstall: true)
        return bundleURL
    }

    /// Downloads one file and verifies it, retrying transient failures.
    private func fetch(
        _ file: File, to destination: URL, onBytes: @escaping @Sendable (Int64) -> Void
    ) async throws {
        let source = remoteRoot.appending(path: file.path)
        let backoff = retryBackoff
        for attempt in 0...backoff.count {
            do {
                try await FileDownload.run(from: source, to: destination, onBytes: onBytes)
                try Self.verify(destination, against: file)
                return
            } catch {
                try? FileManager.default.removeItem(at: destination)
                if error is CancellationError || attempt == backoff.count { throw error }
                Log.recording.warning(
                    "model download \(file.path) failed (attempt \(attempt + 1)), retrying: \(error)")
                try await Task.sleep(for: backoff[attempt])
            }
        }
    }

    static func verify(_ url: URL, against file: File) throws {
        let size = (try FileManager.default.attributesOfItem(atPath: url.path)[.size] as? NSNumber)?.int64Value
        guard size == file.size else {
            throw NemotronModelStoreError.sizeMismatch(path: file.path, expected: file.size, actual: size ?? -1)
        }
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        var hasher = SHA256()
        while let chunk = try handle.read(upToCount: 4 << 20), !chunk.isEmpty {
            hasher.update(data: chunk)
        }
        let digest = hasher.finalize().map { String(format: "%02x", $0) }.joined()
        guard digest == file.sha256 else {
            throw NemotronModelStoreError.checksumMismatch(path: file.path)
        }
    }

    /// Removes abandoned staging folders and, once an install exists, every
    /// other revision's install. Everything under `root` with these names is
    /// this store's own.
    private func removeLeftovers(keepingInstall: Bool) {
        let fm = FileManager.default
        let prefix = installName.split(separator: "-").first.map(String.init) ?? installName
        for name in (try? fm.contentsOfDirectory(atPath: root.path)) ?? [] {
            let isStaging = name.hasPrefix(Self.stagingPrefix)
            let isOtherRevision = keepingInstall && name.hasPrefix(prefix + "-") && name != installName
            guard isStaging || isOtherRevision else { continue }
            do {
                try fm.removeItem(at: root.appending(path: name))
            } catch {
                Log.recording.warning("removing stale model folder \(name) failed: \(error)")
            }
        }
    }
}

enum NemotronModelStoreError: Error, CustomStringConvertible {
    case badStatus(path: String, status: Int)
    case sizeMismatch(path: String, expected: Int64, actual: Int64)
    case checksumMismatch(path: String)

    var description: String {
        switch self {
        case .badStatus(let path, let status): "download of \(path) returned HTTP \(status)"
        case .sizeMismatch(let path, let expected, let actual):
            "\(path) is \(actual) bytes, expected \(expected)"
        case .checksumMismatch(let path): "\(path) failed its SHA-256 check"
        }
    }
}

/// One URLSession download with byte progress, moved to `destination` on
/// completion. Delegate-based so progress arrives while the bytes do; the
/// ephemeral session keeps 200 MB out of the URL cache.
private final class FileDownload: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
    private let destination: URL
    private let onBytes: @Sendable (Int64) -> Void
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Error>?
    private var finishError: Error?

    private init(destination: URL, onBytes: @escaping @Sendable (Int64) -> Void) {
        self.destination = destination
        self.onBytes = onBytes
    }

    static func run(
        from source: URL, to destination: URL, onBytes: @escaping @Sendable (Int64) -> Void
    ) async throws {
        try Task.checkCancellation()
        let download = FileDownload(destination: destination, onBytes: onBytes)
        let session = URLSession(configuration: .ephemeral, delegate: download, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        let task = session.downloadTask(with: source)
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                download.lock.withLock { download.continuation = continuation }
                task.resume()
            }
        } onCancel: {
            task.cancel()
        }
    }

    func urlSession(
        _ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData bytesWritten: Int64,
        totalBytesWritten: Int64, totalBytesExpectedToWrite: Int64
    ) {
        onBytes(totalBytesWritten)
    }

    func urlSession(
        _ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL
    ) {
        // The temporary file is deleted when this returns: move it now.
        var error: Error?
        if let http = downloadTask.response as? HTTPURLResponse, http.statusCode != 200 {
            error = NemotronModelStoreError.badStatus(
                path: downloadTask.originalRequest?.url?.lastPathComponent ?? "?", status: http.statusCode)
        } else {
            do {
                try? FileManager.default.removeItem(at: destination)
                try FileManager.default.moveItem(at: location, to: destination)
            } catch let moveError {
                error = moveError
            }
        }
        lock.withLock { finishError = error }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let continuation = lock.withLock {
            defer { self.continuation = nil }
            return self.continuation
        }
        if let error = error ?? lock.withLock({ finishError }) {
            continuation?.resume(throwing: error)
        } else {
            continuation?.resume()
        }
    }
}
