import XCTest

@testable import FujiMod

@MainActor final class DiagnosticsTests: XCTestCase {
  func testIdleProbeIsSavedLocallyWithPhoneBatteryFields() async throws {
    let recordedAt = Int64(Date().timeIntervalSince1970 * 1000)
    Diagnostics.shared.record("idle.Probe", ["record": 17], at: recordedAt)

    for _ in 0..<40 {
      if let row = ConnectionLog.shared.history.first(where: { $0.signal.timeMs == recordedAt }) {
        XCTAssertEqual(row.signal.event, "receiver.idle.Probe")
        XCTAssertEqual(row.fields["record"], 17)
        XCTAssertNotNil(row.fields["phoneBatteryPermille"])
        XCTAssertNotNil(row.fields["phoneChargeState"])
        XCTAssertEqual(row.fields["phoneBatteryElapsedMs"], -1)
        return
      }
      try await Task.sleep(for: .milliseconds(25))
    }
    XCTFail("Idle probe was not added to the local connection log")
  }
}
