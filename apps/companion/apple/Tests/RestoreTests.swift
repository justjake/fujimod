import XCTest
@testable import FujiMod
final class RestoreTests: XCTestCase {
  @MainActor func testGenerate() throws {
    let entry = PairingEntry()
    entry.name = "Test Hotspot"
    entry.password = "test1234"
    XCTAssertEqual(entry.render(for: TransferPairing(account: UUID().uuidString)), 0)
    entry.clear()
  }
  @MainActor func testClear() throws {
    PersonalHotspot().forget()
    XCTAssertNil(PersonalHotspot().load())
  }
}
