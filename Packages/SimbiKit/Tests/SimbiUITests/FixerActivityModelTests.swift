import CodexKit
import Testing

@testable import SimbiUI

@MainActor
@Suite struct FixerActivityModelTests {
    @Test func startsOff() {
        #expect(FixerActivityModel().status == .off)
    }

    @Test func threadWakesFromOff() {
        let model = FixerActivityModel()
        model.handle(.threadReady)
        #expect(model.status == .waiting)
    }

    @Test func passEventsToggleWorkingAndWaiting() {
        let model = FixerActivityModel()
        model.handle(.threadReady)
        model.handle(.passStarted)
        #expect(model.status == .working)
        model.handle(.passCompleted)
        #expect(model.status == .waiting)
    }

    @Test func doneEndsTheSession() {
        let model = FixerActivityModel()
        model.handle(.threadReady)
        model.handle(.passStarted)
        model.handle(.done)
        #expect(model.status == .done)
    }

    @Test func nextRecordingsThreadWakesFromDone() {
        let model = FixerActivityModel()
        model.handle(.done)
        model.handle(.threadReady)
        #expect(model.status == .waiting)
    }

    @Test func threadReadyDoesNotDemoteAnActivePass() {
        let model = FixerActivityModel()
        model.handle(.passStarted)
        model.handle(.threadReady)
        #expect(model.status == .working)
    }
}
