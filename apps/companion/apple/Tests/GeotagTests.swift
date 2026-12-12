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
    let track = Track()
    track.append(fix(0))
    track.append(fix(120))
    track.append(fix(128, accuracy: -1))
    track.append(fix(134, accuracy: 5500))
    XCTAssertEqual(
      track.closest(to: start.addingTimeInterval(130))?.timestamp, start.addingTimeInterval(120))
    XCTAssertEqual(track.closest(to: start.addingTimeInterval(30))?.timestamp, start)
    XCTAssertNotNil(track.closest(to: start.addingTimeInterval(420)))
    XCTAssertNil(track.closest(to: start.addingTimeInterval(421)))
    XCTAssertNil(track.closest(to: start.addingTimeInterval(-301)))
    track.erase()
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
