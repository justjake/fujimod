import CompanionTypes
import XCTest

@testable import FujiMod

@MainActor final class DeliveryActivityTests: XCTestCase {
  func testActivityKitUsesSharedCurrentAndStalePhases() throws {
    var screen = try AppCore().view().connection.activity
    XCTAssertEqual(DeliveryActivity.ContentState(screen).phase, .listening)
    screen.displayPhase = "importing"
    screen.stalePhase = "disconnected"
    screen.depth = 3
    screen.lastContactMs = 100_000
    let state = DeliveryActivity.ContentState(screen)
    XCTAssertEqual(state.displayPhase(stale: false), .importing)
    XCTAssertEqual(state.displayPhase(stale: true), .disconnected)
    XCTAssertEqual(state.displayPhase(stale: false).tapURL, DeliveryActivity.cameraURL)
    XCTAssertEqual(state.displayPhase(stale: true).tapURL, DeliveryActivity.hotspotURL)
    XCTAssertEqual(state.lastContact, Date(timeIntervalSince1970: 100))
    XCTAssertEqual(state.depth, 3)
  }

  func testSharedMetersCountTheCurrentPhotoOnce() {
    var state = DeliveryActivity.ContentState(phase: .importing, completed: 1, depth: 3, progress: 0.4)
    XCTAssertEqual(Delivery(camera: "X70", state: state, stale: false).photoTitle, "Photo")
    state.filename = "DSCF0002.JPG"
    let photo = Delivery(camera: "X70", state: state, stale: false)
    XCTAssertEqual(photo.photoTitle, "DSCF0002.JPG")
    XCTAssertEqual(photo.total, 4)
    XCTAssertEqual(photo.batch(at: photo.photo), 0.35, accuracy: 0.0001)
    state.depth = 4
    let added = Delivery(camera: "X70", state: state, stale: false)
    XCTAssertEqual(added.total, 5)
    XCTAssertEqual(added.batch(at: added.photo), 0.28, accuracy: 0.0001)
    let saved = Delivery(camera: "X70", state: .init(phase: .complete, completed: 5), stale: false)
    XCTAssertEqual(saved.completed, 5)
    XCTAssertEqual(saved.batch(at: saved.photo), 1)
  }

  func testOnlyCheckPersonalHotspotOpensSettings() {
    XCTAssertEqual(DeliveryActivity.Phase.disconnected.tapURL.absoluteString, "fujimod://personal-hotspot")
    for phase in [DeliveryActivity.Phase.listening, .connected, .importing, .paused, .waiting, .complete] {
      XCTAssertEqual(phase.tapURL.absoluteString, "fujimod://camera")
    }
  }
}
