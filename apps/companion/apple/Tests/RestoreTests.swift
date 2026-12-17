import CompanionTypes
import XCTest
@testable import FujiMod
final class RestoreTests: XCTestCase {
  @MainActor func testMoveRemoteAfterCameraDirectoryUpgrade() throws {
    let suite = UUID().uuidString
    let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    let entry = CameraEntry(id: "first", sync: "credential", playback: "X70", peer: nil,
                            address: "", body: "X70", manual: false, reported: "X70")
    let directory = CameraDirectory(selected: entry.id, entries: [entry])
    defaults.set(Data(try directory.bincodeSerialize()), forKey: "directory")
    defaults.set("X70", forKey: "CameraRemote.profile.first.name")
    defaults.set(42.0, forKey: "CameraRemote.profile.first.contact")

    let book = try XCTUnwrap(Session.savedBook(from: defaults, forKey: "directory"))
    let core = AppCore()
    _ = try core.update(.connection(.restoreDirectory(book)))
    _ = try core.update(.connection(.launch(Launch(camera: nil, paired: nil, resume: false))))
    _ = try core.update(.connection(.movePairing(kind: .remote, from: "first", to: "second", create: true)))
    let moved = try XCTUnwrap(core.view().connection.book)
    defaults.set(["book": Data(try moved.bincodeSerialize())], forKey: "directory")
    let restored = try XCTUnwrap(Session.savedBook(from: defaults, forKey: "directory"))
    XCTAssertEqual(restored.directory.selected, "second")
    XCTAssertEqual(restored.directory.entries.first, entry)
    XCTAssertNil(restored.slots.first?.remoteName)
    XCTAssertEqual(restored.slots.last?.remote, "first")
    XCTAssertEqual(restored.slots.last?.remoteName, "X70")
    XCTAssertEqual(restored.slots.last?.contact, 42)
  }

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
