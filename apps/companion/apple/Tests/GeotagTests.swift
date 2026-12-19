import CompanionTypes
import CoreLocation
import XCTest

@testable import FujiMod

final class GeotagTests: XCTestCase {
  let start = Date(timeIntervalSinceReferenceDate: 10000)
  func fix(_ seconds: Double, accuracy: Double = 200) -> Fix {
    Fix(
      CLLocation(
        coordinate: CLLocationCoordinate2D(latitude: 0, longitude: 0), altitude: 0,
        horizontalAccuracy: accuracy, verticalAccuracy: -1,
        timestamp: start.addingTimeInterval(seconds)))
  }

  @MainActor func testClosestUsableSampleAtCapture() throws {
    let track = AppCore()
    _ = try track.update(.connection(.geotag(.record)))
    _ = try track.update(.connection(.locationPermission(true)))
    func append(_ sample: Fix) { _ = try! track.update(.connection(.sample(sample))) }
    append(fix(0))
    append(fix(120))
    append(fix(128, accuracy: -1))
    append(fix(134, accuracy: 5500))
    XCTAssertEqual(
      track.closest(to: start.addingTimeInterval(130))?.timestamp, start.addingTimeInterval(120))
    XCTAssertEqual(track.closest(to: start.addingTimeInterval(30))?.timestamp, start)
    XCTAssertNotNil(track.closest(to: start.addingTimeInterval(420)))
    XCTAssertNil(track.closest(to: start.addingTimeInterval(421)))
    XCTAssertNil(track.closest(to: start.addingTimeInterval(-301)))
    _ = try track.update(.connection(.geotag(.off)))
    XCTAssertNil(track.closest(to: start))
  }
  func testCameraClock() {
    let date = Capture.date("20261212T100052")
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = .current
    XCTAssertEqual(
      date,
      calendar.date(
        from: DateComponents(year: 2026, month: 12, day: 12, hour: 10, minute: 0, second: 52)))
    for invalid in ["", "20261212", "20260231T000000", "20261212T999999"] {
      XCTAssertNil(Capture.date(invalid))
    }
  }
}

final class AppCoreTests: XCTestCase {
  @MainActor func testLateTransferEndCannotReleaseCurrentTask() {
    let runtime = TransferRuntime()
    defer { runtime.end(2) }
    runtime.begin(1) { _ in XCTFail("Unexpected expiration") }
    runtime.end(1)
    runtime.begin(2) { _ in XCTFail("Unexpected expiration") }
    runtime.end(1)
    XCTAssertEqual(runtime.request, 2)
    runtime.end(2)
    XCTAssertNil(runtime.request)
  }

  #if targetEnvironment(simulator)
    @MainActor func testCodeTrustRequiresExplicitSave() throws {
      let pair = TransferPairing(account: UUID().uuidString)
      let hotspot = PersonalHotspot(account: UUID().uuidString)
      defer { hotspot.forget() }
      let entry = PairingEntry(hotspot: hotspot)
      defer { try? pair.forget() }
      entry.name = "Test Hotspot"
      entry.password = "short"
      XCTAssertEqual(entry.render(for: pair), -2)
      XCTAssertNil(entry.image)
      entry.password = "test1234"
      XCTAssertEqual(entry.render(for: pair), 0)
      XCTAssertNotNil(entry.image)
      XCTAssertTrue(entry.password.isEmpty)
      XCTAssertFalse(try pair.exists())
      try entry.save(in: pair)
      entry.clear()
      XCTAssertNil(entry.image)
      XCTAssertTrue(try pair.exists())
      let key = try pair.key()
      XCTAssertEqual(key.count, 32)
      entry.restoreHotspot()
      XCTAssertEqual(entry.render(for: pair, reuse: true), 0)
      XCTAssertEqual(try pair.key(), key)
    }

    @MainActor func testPersonalHotspotSurvivesCancelAndCameraForget() throws {
      let pair = TransferPairing(account: UUID().uuidString)
      let hotspot = PersonalHotspot(account: UUID().uuidString)
      defer {
        hotspot.forget()
        try? pair.forget()
      }
      let first = PairingEntry(hotspot: hotspot)
      first.restoreHotspot()
      XCTAssertTrue(first.name.isEmpty && first.password.isEmpty)
      first.name = "Test Hotspot"
      first.password = "test1234"
      XCTAssertEqual(first.render(for: pair), 0)
      first.clear()
      XCTAssertFalse(try pair.exists())

      let next = PairingEntry(hotspot: hotspot)
      next.restoreHotspot()
      XCTAssertEqual(next.name, "Test Hotspot")
      XCTAssertEqual(next.password, "test1234")
      next.password = "short"
      next.restoreHotspot()
      XCTAssertEqual(next.render(for: pair), -2)
      XCTAssertEqual(hotspot.load()?.password, "test1234")
      next.name = "New Phone"
      next.password = "updated123"
      XCTAssertEqual(next.render(for: pair), 0)
      try next.save(in: pair)
      next.clear()
      try pair.forget()
      next.restoreHotspot()
      XCTAssertEqual(next.name, "New Phone")
      XCTAssertEqual(next.password, "updated123")
      XCTAssertNil(next.image)
      XCTAssertFalse(try pair.exists())
    }

    func testPairingIsIndependentOfDiscoveryAndRevocable() throws {
      let pairing = TransferPairing(account: UUID().uuidString)
      let other = TransferPairing(account: UUID().uuidString)
      let folder = URL.temporaryDirectory.appending(path: UUID().uuidString)
      defer {
        try? pairing.forget()
        try? FileManager.default.removeItem(at: folder)
      }
      try pairing.prepareTestPeer(in: folder)
      let key = try pairing.key()
      XCTAssertEqual(key.count, 32)
      let original = try pairing.identity()
      XCTAssertThrowsError(try other.key())
      XCTAssertThrowsError(try pairing.store(key))
      try pairing.prepareTestPeer(in: folder)
      let handoff = try Data(contentsOf: folder.appending(path: "RECEIVE.BIN"))
      XCTAssertTrue(handoff == Data(key + [0, 0, 0, 0]))
      XCTAssertTrue(try pairing.identity() == original)
      try pairing.forget()
      XCTAssertThrowsError(try pairing.key())
      try pairing.store(pairing.randomKey())
      XCTAssertTrue(try pairing.identity() != original)
    }
  #endif
}
