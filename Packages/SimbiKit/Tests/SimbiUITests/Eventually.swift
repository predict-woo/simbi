import Foundation
import Testing

/// Waits for something that happens in the background, without a fixed
/// sleep: passes as soon as `condition` holds, ends the test after `timeout`.
/// The timeout is generous because CI's few cores are busy for many seconds.
@MainActor
func eventually(
    timeout: Duration = .seconds(60), sourceLocation: SourceLocation = #_sourceLocation,
    _ condition: () async throws -> Bool
) async throws {
    let deadline = ContinuousClock.now.advanced(by: timeout)
    while try await !condition() {
        try #require(
            ContinuousClock.now < deadline, "timed out waiting", sourceLocation: sourceLocation)
        try await Task.sleep(for: .milliseconds(10))
    }
}
