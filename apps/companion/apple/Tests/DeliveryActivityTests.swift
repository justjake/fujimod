import CompanionTypes
import XCTest

@testable import FujiMod

final class DeliveryActivityTests: XCTestCase {
  private let start = Date(timeIntervalSince1970: 100)
  private func snapshot(_ status: String? = nil, contact: UInt64 = 100_000,
                        issue: String? = nil) -> DeliveryScreen {
    let photo = status.map {
      PhotoTransfer(completed: 2, depth: 1, total: 3, received: 64, size: 100,
                    photoProgress: 0.64, queueProgress: 0.88, kilobytesPerSecond: 486,
                    remainingSeconds: 12, status: $0)
    }
    return DeliveryScreen(current: photo, lastContactMs: contact, peer: nil,
                          address: "", issue: issue, history: [])
  }

  func testFirstContactOnceAndNoIdleTimeoutWarning() {
    var session = DeliverySession()
    session.render(snapshot(), at: start)
    XCTAssertFalse(session.announced)
    XCTAssertEqual(session.state.phase, .listening)
    session.hello(at: start)
    XCTAssertTrue(session.announced)
    XCTAssertEqual(session.state.phase, .connected)
    session.hello(at: start.addingTimeInterval(5))
    XCTAssertEqual(session.staleDate, start.addingTimeInterval(8))
    XCTAssertEqual(session.state.displayPhase(stale: true), .listening)
  }

  func testTransferStalenessAndWiFiRecovery() {
    var session = DeliverySession()
    session.routeChanged(wifi: false)
    session.render(snapshot("Receiving"), at: start)
    session.render(snapshot("Receiving"), at: start.addingTimeInterval(15))
    XCTAssertEqual(session.staleDate, start.addingTimeInterval(20))
    XCTAssertEqual(session.state.displayPhase(stale: true), .waiting)
    session.routeChanged(wifi: true)
    XCTAssertEqual(session.state.displayPhase(stale: false), .importing)
    XCTAssertEqual(session.state.displayPhase(stale: true), .disconnected)
    XCTAssertEqual(session.state.progress, 0.64)
    session.render(snapshot("Receiving", contact: 122_000), at: start.addingTimeInterval(22))
    XCTAssertFalse(session.state.switchedToWiFi)
    XCTAssertEqual(session.staleDate, start.addingTimeInterval(42))
  }

  func testPauseFailureAndNextBatch() {
    var session = DeliverySession()
    session.routeChanged(wifi: true)
    session.render(snapshot("Paused"), at: start)
    XCTAssertEqual(session.state.phase, .paused)
    XCTAssertNil(session.staleDate)
    session.render(snapshot(issue: "Interrupted"), at: start)
    XCTAssertEqual(session.state.displayPhase(stale: false), .waiting)
    XCTAssertEqual(session.state.depth, 1)
    session.render(snapshot("Receiving"), at: start)
    session.render(snapshot(), at: start)
    XCTAssertEqual(session.state.phase, .complete)
    XCTAssertEqual(session.state.completed, 3)
    XCTAssertEqual(session.staleDate, start.addingTimeInterval(8))
    XCTAssertEqual(session.state.displayPhase(stale: true), .listening)
    session.render(snapshot("Receiving", contact: 200_000), at: start.addingTimeInterval(100))
    XCTAssertEqual(session.state.phase, .importing)
    XCTAssertTrue(session.announced)
  }
}
