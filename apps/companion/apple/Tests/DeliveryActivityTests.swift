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
    XCTAssertEqual(state.lastContact, Date(timeIntervalSince1970: 100))
    XCTAssertEqual(state.depth, 3)
  }
}
