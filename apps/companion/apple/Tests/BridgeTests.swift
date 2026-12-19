import CompanionTypes
import XCTest

@testable import FujiMod

@MainActor final class BridgeTests: XCTestCase {
  private func write(_ app: AppCore) throws -> Request {
    let action = try XCTUnwrap(app.view().apply)
    let requests = try app.update(action.event)
    let write = try XCTUnwrap(requests.first { if case .write = $0.effect { true } else { false } })
    XCTAssertFalse(try XCTUnwrap(app.view().apply).enabled)
    XCTAssertFalse(
      try app.update(action.event).contains {
        if case .write = $0.effect { true } else { false }
      })
    return write
  }

  func testCameraSwitchDuringWrite() throws {
    let app = AppCore(studio: true)
    XCTAssertEqual(try app.view().destinations.map(\.tab), [.camera, .record, .review, .settings])
    XCTAssertEqual(try app.view().settings.detail?.title, "Evergreen")
    XCTAssertNil(try app.view().current)
    let request = try write(app)
    _ = try app.update(.selectCamera("X100T"))
    _ = try app.resolve(request.id, Outcome.confirmed.bincodeSerialize())
    XCTAssertNil(try app.view().current)
    _ = try app.update(.selectCamera("X70"))
    XCTAssertEqual(try app.view().apply?.title, "Current on X70")
    let clear = try write(app)
    XCTAssertEqual(try app.view().apply?.title, "Clearing…")
    _ = try app.resolve(clear.id, Outcome.confirmed.bincodeSerialize())
    XCTAssertNil(try app.view().current)
  }

  func testFaultsAndReadback() throws {
    for result in [Outcome.rejected, .timedOut, .disconnected] {
      let app = AppCore(studio: true)
      let request = try write(app)
      _ = try app.resolve(request.id, result.bincodeSerialize())
      XCTAssertNotNil(try app.view().issue)
      XCTAssertNil(try app.view().current)
      if result != .rejected {
        XCTAssertTrue(try app.view().needsRefresh)
        let read = try XCTUnwrap(
          app.update(try XCTUnwrap(app.view().apply).event).first {
            if case .read = $0.effect { true } else { false }
          })
        _ = try app.resolve(read.id, Current(setting: 1).bincodeSerialize())
        XCTAssertEqual(try app.view().current, 1)
        XCTAssertFalse(try app.view().needsRefresh)
      }
    }
  }

  func testOneReceiveRequestForBothProtocols() throws {
    let app = AppCore()
    _ = try app.update(.connection(.restorePeer("192.168.1.5")))
    _ = try app.update(.connection(.launch(Launch(camera: "X70", paired: "paired", resume: false))))
    _ = try app.update(.connection(.editAddress("192.168.1.6")))
    let authorization = try XCTUnwrap(app.update(.connection(.start)).first { if case .authorize = $0.effect { true } else { false } })
    let requests = try app.resolve(authorization.id, Grant(allowed: true).bincodeSerialize())
    let workers = requests.compactMap { request -> Receive? in
      if case .device(.receive(let worker)) = request.effect { return worker }
      return nil
    }
    XCTAssertEqual(workers, [Receive(address: "192.168.1.6", camera: "X70", paired: true)])
    XCTAssertEqual(try app.view().connection.camera, "paired")
    XCTAssertEqual(try app.view().connection.cameras.map(\.id), ["paired"])
    XCTAssertEqual(try app.view().connection.stockCamera, "X70")
    let switching = try app.update(.connection(.addCamera("new")))
    XCTAssertTrue(switching.contains { if case .device(.stop) = $0.effect { true } else { false } })
    XCTAssertNil(try app.view().connection.stockCamera)
    XCTAssertEqual(try app.view().connection.displayName, "Camera")
    XCTAssertNil(try app.view().connection.illustration)
    _ = try app.update(.connection(.ended))
    XCTAssertEqual(try app.view().connection.primary, "Pause")
  }

  func testFreshInstallListensAndAnExplicitPauseSurvivesLaunch() throws {
    for saved in [nil, false, true] as [Bool?] {
      let app = AppCore()
      let effects = try app.update(.connection(.launch(Launch(camera: nil, paired: nil, resume: saved))))
      let screen = try app.view().connection
      XCTAssertEqual(screen.cameras.map(\.name), ["Camera"])
      XCTAssertNil(screen.illustration)
      XCTAssertNil(screen.stockCamera)
      let access = effects.filter { if case .authorize = $0.effect { true } else { false } }
      XCTAssertEqual(access.count, saved == false ? 0 : 1)
      if let request = access.first {
        let tasks = try app.resolve(request.id, Grant(allowed: true).bincodeSerialize())
        XCTAssertEqual(tasks.filter { if case .device(.receive) = $0.effect { true } else { false } }.count, 1)
        XCTAssertEqual(try app.view().connection.primary, "Pause")
        let pause = try app.update(.connection(.stop))
        XCTAssertTrue(pause.contains { if case .device(.resume(false)) = $0.effect { true } else { false } })
        _ = try app.update(.connection(.ended))
      }
      XCTAssertEqual(try app.view().connection.primary, "Resume")
    }
  }

  func testStopBeforePermission() throws {
    let app = AppCore()
    _ = try app.update(.connection(.launch(Launch(camera: "X100T 📷", paired: nil, resume: false))))
    let prompt = try XCTUnwrap(
      app.update(.connection(.start)).first {
        if case .authorize = $0.effect { true } else { false }
      })
    _ = try app.update(.connection(.stop))
    let late = try app.resolve(prompt.id, Grant(allowed: true).bincodeSerialize())
    XCTAssertFalse(late.contains { if case .device(.receive) = $0.effect { true } else { false } })
    XCTAssertEqual(try app.view().connection.primary, "Resume")
  }

  func testImportedOriginalRemixesThroughTheFileAdapter() async throws {
    let folder = URL.temporaryDirectory.appending(path: UUID().uuidString)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let files = RecipeFiles(folder: folder)
    let document =
      #"{"name":"Night","film_simulation":"Classic Chrome","source_url":"https://example.org/night","author":"Studio"}"#
    let source = folder.appending(path: "NIGHT.JSN")
    try Data(document.utf8).write(to: source)
    func open() async throws -> AppCore {
      let app = AppCore()
      _ = try app.update(.connection(.launch(Launch(camera: nil, paired: nil, resume: false))))
      _ = try app.update(.library(await files.load()))
      return app
    }
    let app = try await open()
    func persist(_ event: LibraryEvent) async throws {
      for request in try app.update(.library(event)) {
        if case .file(.saveRecipes(let id, let content)) = request.effect {
          _ = try app.update(.library(await files.save(id, content: content)))
          return
        }
      }
      XCTFail("Expected a file write")
    }
    try await persist(files.read(source))
    XCTAssertEqual(try app.view().settings.detail?.remix, "Remix")
    _ = try app.update(.library(.remix))
    _ = try app.update(.library(.change(key: "name", value: "Dusk")))
    try await persist(.save)
    let restored = try await open()
    XCTAssertEqual(try restored.view().settings.rows.map(\.title), ["Dusk", "Night"])
    _ = try restored.update(.library(.filter(id: "Mine")))
    XCTAssertEqual(try restored.view().settings.rows.map(\.title), ["Dusk"])
    XCTAssertEqual(try String(contentsOf: source, encoding: .utf8), document)
  }

  func testTimelineAcrossCrux() throws {
    let app = AppCore()
    func record(_ event: String, connection: Int64, detail: Int64 = 0) throws -> TimelineScreen {
      let item = Signal(id: UUID().uuidString, timeMs: 1000, session: 1, event: event,
                        fields: ["connection": connection, "detail": detail, "lastFailure": 8])
      _ = try app.update(.timeline(.record(item)))
      return try XCTUnwrap(app.view().timeline)
    }
    XCTAssertNil(try record("camera.Report", connection: 1).alert)
    XCTAssertNil(try record("receiver.ReadOffer", connection: 2, detail: 3).alert)
    XCTAssertNil(try record("camera.Report", connection: 3).alert)
    let failed = try record("receiver.ReadOffer", connection: 3, detail: 3)
    XCTAssertEqual(failed.alert, "phoneRejected")
    XCTAssertEqual(failed.rows.first?.errors, true)
    XCTAssertNil(try record("receiver.Authenticated", connection: 4).alert)
  }

  func testPairedReceiptScopeMatchesAndroid() {
    var scope = [UInt8](repeating: 0, count: 32)
    XCTAssertTrue(fm_pairing_identity([UInt8](repeating: 7, count: 32), &scope))
    XCTAssertEqual(String(decoding: scope, as: UTF8.self), "3ae2c4d4f2ae37257f7403c52063c7b7")
  }
}
