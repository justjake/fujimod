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

  func testClosestUsableSampleAtCapture() {
    let track = AppCore()
    _ = track.dispatch(.init(event: "invoke", action: "geotag"))
    _ = track.dispatch(.init(event: "locationPermission", granted: true))
    func append(_ sample: Fix) { _ = track.dispatch(.init(event: "location", fix: sample)) }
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
    _ = track.dispatch(.init(event: "invoke", action: "geotag"))
    XCTAssertNil(track.closest(to: start))
  }
  func testCameraClock() {
    let date = Capture(filename: "A.JPG", capture_date: "20261212T100052", size: 12).time
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = .current
    XCTAssertEqual(
      date,
      calendar.date(
        from: DateComponents(year: 2026, month: 12, day: 12, hour: 10, minute: 0, second: 52)))
    for invalid in ["", "20261212", "20260231T000000", "20261212T999999"] {
      XCTAssertNil(Capture(filename: "A.JPG", capture_date: invalid, size: 12).time)
    }
  }
}

final class AppCoreTests: XCTestCase {
  func testMenusAndAuthorizationAcrossBridge() {
    let app = AppCore()
    let first = app.dispatch(
      .init(event: "launch", name: "FUJI-TEST", hotspot: true, resume: false)
    ).view
    XCTAssertEqual(first.destinations.map(\.id), ["camera", "photos", "settings", "recipes"])
    let register = first.settings[0].controls[0]
    XCTAssertTrue(register.enabled)
    let started = app.dispatch(.init(event: "invoke", action: register.action))
    XCTAssertEqual(started.effects.first?.effect, .receive)
    XCTAssertFalse(started.view.settings[0].controls[0].enabled)
    XCTAssertEqual(started.view.tab, "camera")
    let stopping = app.dispatch(.init(event: "invoke", action: started.view.primary.action))
    XCTAssertEqual(stopping.effects.last?.effect, .stop)
    let stopped = app.dispatch(.init(event: "ended", run: started.effects.first?.run))
    XCTAssertEqual(stopped.view.primary.action, register.action)
  }

  func testReceiptAndDetailDispatch() throws {
    let core = AppCore()
    let photo = Capture(filename: "DSCF0001.JPG", capture_date: "20261212T100052", size: 300)
    let history = ["a", "b"].enumerated().map { index, id in
      Receipt(
        item: Delivery(id: id, camera: "X70", photo: photo),
        saved: Date(timeIntervalSinceReferenceDate: Double(100 - index)), tagged: false, assetID: id
      )
    }
    let loaded = core.dispatch(.init(event: "history", items: history))
    XCTAssertEqual(loaded.view.history.first?.id, "a")
    _ = core.dispatch(.init(event: "photoAccess", granted: true))
    let opened = core.dispatch(.init(event: "invoke", action: "open", id: "a"))
    XCTAssertEqual(opened.effects.first?.effect, .fetch)
    let next = try XCTUnwrap(opened.view.detail?.next)
    let second = core.dispatch(.init(event: "invoke", action: next.action))
    XCTAssertEqual(second.effects.first?.id, "b")
    XCTAssertEqual(second.view.detail?.position, "2 of 2")
    let loadedAsset = core.dispatch(
      .init(event: "asset", id: "b", available: true, editable: true, located: false))
    XCTAssertNil(loadedAsset.view.detail?.fullSize)
    XCTAssertEqual(loadedAsset.view.detail?.edit?.action, "editLocation")
  }
}
