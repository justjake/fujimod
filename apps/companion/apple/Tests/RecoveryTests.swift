import XCTest
import Security
@testable import FujiMod
final class RecoveryTests: XCTestCase {
  func testLocatePriorKeyAndPreserveStoppedStateAndForget() throws {
    let id = UUID()
    let prefix = "test-" + id.uuidString + "-"
    let store = PairingAnchor(account: id.uuidString, prefix: prefix)
    let pair = TransferPairing(account: prefix + id.uuidString)
    defer {
      try? pair.forget()
      SecItemDelete([kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: "com.fujimod.companion.identity",
        kSecAttrAccount as String: id.uuidString, kSecUseDataProtectionKeychain as String: true] as CFDictionary)
    }
    try pair.store(pair.randomKey())
    let expected = try pair.identity()
    let restored = try store.resolve(local: nil, receive: nil)
    XCTAssertEqual(restored.guid, id)
    XCTAssertTrue(restored.receive)
    XCTAssertEqual(try TransferPairing(account: prefix + restored.guid.uuidString).identity(), expected)
    try store.save(.init(guid: id, receive: false))
    let stopped = try store.resolve(local: nil, receive: nil)
    XCTAssertEqual(stopped.guid, id)
    XCTAssertFalse(stopped.receive)
    try pair.forget()
    let stale = TransferPairing(account: prefix + UUID().uuidString)
    try stale.store(stale.randomKey())
    defer { try? stale.forget() }
    XCTAssertEqual(try store.resolve(local: nil, receive: nil), stopped)
    XCTAssertFalse(try pair.exists())
  }
}
