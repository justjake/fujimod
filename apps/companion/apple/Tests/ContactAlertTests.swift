import UserNotifications
import XCTest
@testable import FujiMod

@MainActor final class ContactAlertTests: XCTestCase {
  private let before = Date(timeIntervalSince1970: 100)
  private func expectation(_ camera: String = "camera", endpoint: String = "sync",
                           due: Int64 = 110_000, alert: Int64 = 115_000,
                           contact: Int64 = 100_000) -> ContactExpectation {
    ContactExpectation(camera: camera, endpoint: endpoint, name: "X70",
      expectAtMs: due, alertAtMs: alert, lastContactMs: contact)!
  }

  func testGraceBoundaryAndClearedProjection() {
    let value = expectation()
    XCTAssertFalse(value.overdue(at: Date(timeIntervalSince1970: 114.999)))
    XCTAssertTrue(value.overdue(at: Date(timeIntervalSince1970: 115)))
    XCTAssertNil(ContactExpectation(camera: "a", endpoint: "a", name: "X70",
      expectAtMs: nil, alertAtMs: 115_000, lastContactMs: nil))
    XCTAssertNil(ContactExpectation(camera: "a", endpoint: "a", name: "X70",
      expectAtMs: 110_000, alertAtMs: nil, lastContactMs: nil))
    XCTAssertNil(ContactExpectation(camera: "a", endpoint: "a", name: "X70",
      expectAtMs: 110_000, alertAtMs: 109_000, lastContactMs: nil))
  }

  func testSchedulesOncePerCameraAndReplacesAuthenticatedContact() async throws {
    let center = FakeContactAlertCenter()
    let alerts = ContactAlerts(center: center, now: { self.before })
    let first = expectation()
    let other = expectation("other", endpoint: "playback")
    alerts.update([first.camera: first, other.camera: other])
    await alerts.settled()
    XCTAssertEqual(center.pending.count, 2)
    let request = try XCTUnwrap(center.pending[first.identifier])
    XCTAssertEqual((request.trigger as? UNTimeIntervalNotificationTrigger)?.timeInterval, 15)
    XCTAssertTrue(first.matches(request.content.userInfo))
    alerts.update([first.camera: first, other.camera: other])
    await alerts.settled()
    XCTAssertEqual(center.additions.count, 2)

    let next = expectation(due: 120_000, alert: 125_000, contact: 110_000)
    center.delivered.insert(first.identifier)
    alerts.update([next.camera: next, other.camera: other])
    await alerts.settled()
    XCTAssertEqual(center.additions.count, 3)
    XCTAssertFalse(center.delivered.contains(first.identifier))
    XCTAssertTrue(next.matches(try XCTUnwrap(center.pending[next.identifier]).content.userInfo))
    XCTAssertFalse(alerts.isCurrent(request))
    alerts.update([other.camera: other]) // Unpair one camera.
    await alerts.settled()
    XCTAssertEqual(Set(center.pending.keys), [other.identifier])
    alerts.update([:]) // Stop the receiver.
    await alerts.settled()
    XCTAssertTrue(center.pending.isEmpty)
  }

  func testPermissionChangesAndNoOverdueReplay() async {
    let center = FakeContactAlertCenter()
    center.allowed = false
    let alerts = ContactAlerts(center: center, now: { self.before })
    let value = expectation()
    alerts.update([value.camera: value])
    await alerts.settled()
    XCTAssertTrue(center.pending.isEmpty)
    center.allowed = true
    alerts.update(alerts.expectations, refresh: true)
    await alerts.settled()
    XCTAssertEqual(center.pending.count, 1)
    center.allowed = false
    alerts.update(alerts.expectations, refresh: true)
    await alerts.settled()
    XCTAssertTrue(center.pending.isEmpty)

    let overdueCenter = FakeContactAlertCenter()
    overdueCenter.pending[value.identifier] = center.additions.first
    let overdue = ContactAlerts(center: overdueCenter, now: { Date(timeIntervalSince1970: 200) })
    overdue.update([value.camera: value])
    await overdue.settled()
    XCTAssertTrue(overdueCenter.pending.isEmpty)
    XCTAssertNotNil(overdue.prompt(endpoint: "sync", at: Date(timeIntervalSince1970: 200)))
  }

  func testDismissIsScopedToExpectationAndEndpoint() async throws {
    let center = FakeContactAlertCenter()
    var time = before
    let alerts = ContactAlerts(center: center, now: { time })
    let first = expectation()
    alerts.update([first.camera: first])
    await alerts.settled()
    let old = try XCTUnwrap(center.pending[first.identifier])
    time = Date(timeIntervalSince1970: 115)
    XCTAssertTrue(alerts.isCurrent(old))
    XCTAssertNotNil(alerts.prompt(endpoint: "sync", at: time))
    XCTAssertNil(alerts.prompt(endpoint: "playback", at: time))
    alerts.dismiss(first)
    await alerts.settled()
    XCTAssertNil(alerts.prompt(endpoint: "sync", at: time))
    XCTAssertFalse(alerts.isCurrent(old))
    XCTAssertTrue(center.pending.isEmpty)
    let next = expectation(due: 120_000, alert: 125_000, contact: 110_000)
    alerts.update([next.camera: next])
    await alerts.settled()
    alerts.dismiss(first) // A stale UI action cannot dismiss the new expectation.
    XCTAssertNotNil(alerts.prompt(endpoint: "sync", at: Date(timeIntervalSince1970: 125)))
  }

  func testStopWaitsForInFlightAddThenRemovesIt() async {
    let center = FakeContactAlertCenter()
    center.holdAdd = true
    let alerts = ContactAlerts(center: center, now: { self.before })
    let first = expectation()
    alerts.update([first.camera: first])
    // Yield until the fake OS has accepted an add but has not completed it.
    while center.resumeAdd == nil { await Task.yield() }
    alerts.update([:])
    center.resumeAdd?.resume()
    await alerts.settled()
    XCTAssertTrue(center.pending.isEmpty)
  }

  func testRelaunchCleansOrphanedContactAlertsOnly() async {
    let center = FakeContactAlertCenter()
    let old = expectation()
    center.delivered = [old.identifier, "incoming.camera"]
    let alerts = ContactAlerts(center: center, now: { self.before })
    alerts.update([:], refresh: true)
    await alerts.settled()
    XCTAssertEqual(center.delivered, ["incoming.camera"])
  }

  private func withRecoveryStore(_ test: (UserDefaults) async throws -> Void) async rethrows {
    let suite = "ContactRecoveryTests." + UUID().uuidString
    let defaults = UserDefaults(suiteName: suite)!
    defer { defaults.removePersistentDomain(forName: suite) }
    try await test(defaults)
  }

  func testColdLaunchRestoresOnlyAfterPairingValidationWithoutReplayingExpiredAlert() async {
    await withRecoveryStore { defaults in
      let value = expectation()
      let first = ContactAlerts(center: FakeContactAlertCenter(), now: { self.before }, defaults: defaults)
      first.update([value.camera: value])
      await first.settled()
      let center = FakeContactAlertCenter()
      let time = Date(timeIntervalSince1970: 200)
      let restored = ContactAlerts(center: center, now: { time }, defaults: defaults)
      XCTAssertNil(restored.prompt(endpoint: "sync", at: time))
      restored.refresh() // Foreground can arrive before the pairing book.
      await restored.settled()
      restored.render([:], pairedEndpoints: [value.camera: [value.endpoint]], authenticatedContacts: [:])
      await restored.settled()
      XCTAssertEqual(restored.prompt(endpoint: "sync", at: time), value)
      XCTAssertTrue(center.additions.isEmpty)
      XCTAssertTrue(center.pending.isEmpty)
    }
  }

  func testNewerContactClearsSavedPromptAndRejectsOldProjectionAcrossAnotherLaunch() async {
    await withRecoveryStore { defaults in
      let value = expectation()
      let first = ContactAlerts(center: FakeContactAlertCenter(), defaults: defaults)
      first.update([value.camera: value])
      await first.settled()
      let second = ContactAlerts(center: FakeContactAlertCenter(), defaults: defaults)
      second.render([:], pairedEndpoints: [value.camera: [value.endpoint]],
        authenticatedContacts: [value.camera: 120_000])
      await second.settled()
      XCTAssertTrue(second.expectations.isEmpty)
      let third = ContactAlerts(center: FakeContactAlertCenter(), defaults: defaults)
      third.render([value.camera: value], pairedEndpoints: [value.camera: [value.endpoint]],
        authenticatedContacts: [:])
      await third.settled()
      XCTAssertTrue(third.expectations.isEmpty)
    }
  }

  func testDismissStopAndUnpairSurviveProcessDeathAndRejectSameContactWithNewDeadline() async {
    for action in ["dismiss", "stop", "unpair"] {
      await withRecoveryStore { defaults in
        let value = expectation()
        let first = ContactAlerts(center: FakeContactAlertCenter(), defaults: defaults)
        first.update([value.camera: value])
        switch action {
        case "dismiss": first.dismiss(value)
        case "stop": first.stop()
        default: first.render([:], pairedEndpoints: [:], authenticatedContacts: [:])
        }
        await first.settled()
        let center = FakeContactAlertCenter()
        let time = Date(timeIntervalSince1970: 200)
        let restored = ContactAlerts(center: center, now: { time }, defaults: defaults)
        restored.render([:], pairedEndpoints: [value.camera: [value.endpoint]], authenticatedContacts: [:])
        await restored.settled()
        XCTAssertNil(restored.prompt(endpoint: "sync", at: time), action)
        // A changed deadline alone is not new authenticated contact.
        let changed = expectation(due: 210_000, alert: 215_000)
        restored.render([changed.camera: changed], pairedEndpoints: [changed.camera: [changed.endpoint]],
          authenticatedContacts: [changed.camera: 100_000])
        await restored.settled()
        XCTAssertNil(restored.prompt(endpoint: "sync", at: Date(timeIntervalSince1970: 220)), action)
        XCTAssertTrue(center.additions.isEmpty, action)
      }
    }
  }

  func testSavedEndpointMustStillBePairedAndLiveClearIsNotRestored() async {
    await withRecoveryStore { defaults in
      let value = expectation()
      let first = ContactAlerts(center: FakeContactAlertCenter(), defaults: defaults)
      first.update([value.camera: value])
      await first.settled()
      let restored = ContactAlerts(center: FakeContactAlertCenter(), defaults: defaults)
      restored.render([:], pairedEndpoints: [value.camera: ["different-endpoint"]], authenticatedContacts: [:])
      await restored.settled()
      XCTAssertTrue(restored.expectations.isEmpty)
      let next = expectation(due: 220_000, alert: 225_000, contact: 210_000)
      restored.render([next.camera: next], pairedEndpoints: [next.camera: [next.endpoint]],
        authenticatedContacts: [next.camera: 210_000])
      await restored.settled()
      restored.render([:], pairedEndpoints: [next.camera: [next.endpoint]], authenticatedContacts: [:])
      await restored.settled()
      XCTAssertTrue(restored.expectations.isEmpty)
    }
  }

  func testDismissDuringInFlightAddCancelsAndRemainsDismissedOnRelaunch() async {
    await withRecoveryStore { defaults in
      let value = expectation()
      let center = FakeContactAlertCenter()
      center.holdAdd = true
      let first = ContactAlerts(center: center, now: { self.before }, defaults: defaults)
      first.update([value.camera: value])
      while center.resumeAdd == nil { await Task.yield() }
      first.dismiss(value)
      center.resumeAdd?.resume()
      await first.settled()
      XCTAssertTrue(center.pending.isEmpty)
      let restored = ContactAlerts(center: center, now: { Date(timeIntervalSince1970: 200) }, defaults: defaults)
      restored.render([:], pairedEndpoints: [value.camera: [value.endpoint]], authenticatedContacts: [:])
      await restored.settled()
      XCTAssertNil(restored.prompt(endpoint: "sync", at: Date(timeIntervalSince1970: 200)))
    }
  }

}

@MainActor private final class FakeContactAlertCenter: ContactAlertCenter {
  var allowed = true
  var pending: [String: UNNotificationRequest] = [:]
  var delivered: Set<String> = []
  var additions: [UNNotificationRequest] = []
  var holdAdd = false
  var resumeAdd: CheckedContinuation<Void, Never>?
  func authorized() async -> Bool { allowed }
  func identifiers() async -> Set<String> {
    Set(pending.keys).union(delivered).filter { $0.hasPrefix(ContactExpectation.prefix) }
  }
  func add(_ request: UNNotificationRequest) async throws {
    additions.append(request)
    if holdAdd { await withCheckedContinuation { resumeAdd = $0 } }
    pending[request.identifier] = request
  }
  func remove(_ identifiers: [String]) {
    for id in identifiers {
      pending.removeValue(forKey: id)
      delivered.remove(id)
    }
  }
}
