import Testing

@testable import SimbiAudio

@MainActor @Suite struct ModelWarmupStateTests {
    @Test func lifecycleReachesReady() {
        let state = ModelWarmupState()
        #expect(state.phase == .idle)
        state.begin()
        #expect(state.phase == .downloading(fraction: 0, detail: "Preparing"))
        state.report(fraction: 0.5, detail: "file 3 of 9")
        #expect(state.phase == .downloading(fraction: 0.5, detail: "file 3 of 9"))
        state.finish()
        #expect(state.phase == .ready)
    }

    @Test func progressNeverMovesBackwards() {
        let state = ModelWarmupState()
        state.begin()
        state.report(fraction: 0.4, detail: "file 9 of 9")
        // A retried file restarts its byte count.
        state.report(fraction: 0.3, detail: "file 9 of 9")
        #expect(state.phase == .downloading(fraction: 0.4, detail: "file 9 of 9"))
        // A new attempt starts from zero again.
        state.fail(message: "offline")
        state.begin()
        state.report(fraction: 0.1, detail: "file 1 of 9")
        #expect(state.phase == .downloading(fraction: 0.1, detail: "file 1 of 9"))
    }

    @Test func failureThenRetryRestarts() {
        let state = ModelWarmupState()
        state.begin()
        state.fail(message: "offline")
        #expect(state.phase == .failed(message: "offline"))
        state.begin()
        #expect(state.phase == .downloading(fraction: 0, detail: "Preparing"))
    }

    @Test func readyIsTerminalAgainstLateReports() {
        let state = ModelWarmupState()
        state.begin()
        state.finish()
        state.report(fraction: 0.2, detail: "file 1 of 9")
        #expect(state.phase == .ready)
    }
}
