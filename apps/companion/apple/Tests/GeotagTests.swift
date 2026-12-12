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
    _ = track.dispatch(.invoke(action: "geotag"))
    _ = track.dispatch(.locationPermission(granted: true))
    func append(_ sample: Fix) { _ = track.dispatch(.location(fix: sample)) }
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
    _ = track.dispatch(.invoke(action: "geotag"))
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
  @MainActor func testLateTransferEndCannotReleaseCurrentTask() {
    let runtime = TransferRuntime()
    defer { runtime.end(2) }
    runtime.begin(1) { _ in XCTFail("Unexpected expiration") }
    runtime.end(1)
    runtime.begin(2) { _ in XCTFail("Unexpected expiration") }
    runtime.end(1)
    XCTAssertEqual(runtime.request, 2)
    runtime.end(2)
    XCTAssertNil(runtime.request)
  }

  #if targetEnvironment(simulator)
    @MainActor func testCodeTrustRequiresExplicitSave() throws {
      let pair = TransferPairing(account: UUID().uuidString)
      let entry = PairingEntry()
      defer { try? pair.forget() }
      entry.name = "Test Hotspot"
      entry.password = "short"
      XCTAssertEqual(entry.render(for: pair), -2)
      XCTAssertNil(entry.image)
      entry.password = "test1234"
      XCTAssertEqual(entry.render(for: pair), 0)
      XCTAssertNotNil(entry.image)
      XCTAssertTrue(entry.password.isEmpty)
      XCTAssertFalse(try pair.exists())
      try entry.save(in: pair)
      entry.clear()
      XCTAssertNil(entry.image)
      XCTAssertTrue(try pair.exists())
      XCTAssertEqual(try pair.key().count, 32)
    }

    func testPairingIsIndependentOfDiscoveryAndRevocable() throws {
      let pairing = TransferPairing(account: UUID().uuidString)
      let other = TransferPairing(account: UUID().uuidString)
      let folder = URL.temporaryDirectory.appending(path: UUID().uuidString)
      defer {
        try? pairing.forget()
        try? FileManager.default.removeItem(at: folder)
      }
      try pairing.prepareTestPeer(in: folder)
      let key = try pairing.key()
      XCTAssertEqual(key.count, 32)
      let original = try pairing.identity()
      XCTAssertThrowsError(try other.key())
      XCTAssertThrowsError(try pairing.store(key))
      try pairing.prepareTestPeer(in: folder)
      let handoff = try Data(contentsOf: folder.appending(path: "RECEIVE.BIN"))
      XCTAssertTrue(handoff == Data(key + [0, 0, 0, 0]))
      XCTAssertTrue(try pairing.identity() == original)
      try pairing.forget()
      XCTAssertThrowsError(try pairing.key())
      try pairing.store(pairing.randomKey())
      XCTAssertTrue(try pairing.identity() != original)
    }
  #endif

  func testImportedOriginalRemixesThroughTheFileAdapter() async throws {
    let folder = URL.temporaryDirectory.appending(path: UUID().uuidString)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let files = RecipeFiles(folder: folder)
    let document =
      #"{"name":"Night","film_simulation":"Classic Chrome","source_url":"https://example.org/night","author":"Studio"}"#
    let source = folder.appending(path: "NIGHT.JSN")
    try Data(document.utf8).write(to: source)
    let core = AppCore()
    _ = core.dispatch(.navigate(tab: .recipes))
    _ = core.dispatch(.recipes(event: await files.load()))
    let frame = core.dispatch(.recipes(event: await files.read(source)))
    guard case .saveRecipes(let request, let content) = frame.effects.first else {
      return XCTFail()
    }
    let saved = core.dispatch(.recipes(event: await files.save(request, content: content)))
    XCTAssertEqual(saved.view.recipes?.detail?.edit, "Remix")
    _ = core.dispatch(.recipes(event: .edit))
    _ = core.dispatch(.recipes(event: .change(key: "name", value: "Dusk")))
    let remix = core.dispatch(.recipes(event: .save))
    guard case .saveRecipes(let next, let data) = remix.effects.first else { return XCTFail() }
    _ = core.dispatch(.recipes(event: await files.save(next, content: data)))
    let reopened = AppCore()
    _ = reopened.dispatch(.navigate(tab: .recipes))
    let library = reopened.dispatch(.recipes(event: await files.load()))
    XCTAssertEqual(library.view.recipes?.rows.map(\.title), ["Dusk", "Night"])
    let mine = reopened.dispatch(.recipes(event: .filter(id: "My Recipes")))
    XCTAssertEqual(mine.view.recipes?.rows.map(\.title), ["Dusk"])
    XCTAssertEqual(try String(contentsOf: source, encoding: .utf8), document)
  }

  func testMenusAndAuthorizationAcrossBridge() {
    let app = AppCore()
    let first = app.dispatch(
      .launch(name: "FUJI-TEST", hotspot: true, resume: false)
    ).view
    XCTAssertEqual(first.destinations.map(\.id), [.camera, .photos, .settings, .recipes])
    let register = first.settings[0].controls[0]
    XCTAssertTrue(register.enabled)
    let started = app.dispatch(.invoke(action: register.action))
    guard case .receive(let run, false, nil) = started.effects.first else {
      return XCTFail("Expect registration")
    }
    XCTAssertFalse(started.view.settings[0].controls[0].enabled)
    XCTAssertEqual(started.view.tab, .camera)
    let stopping = app.dispatch(.invoke(action: started.view.primary.action))
    guard case .stop = stopping.effects.last else { return XCTFail("Expect stop") }
    let stopped = app.dispatch(.ended(run: run))
    XCTAssertEqual(stopped.view.primary.action, "pair")
    XCTAssertEqual(stopped.view.alternative?.action, register.action)
    XCTAssertEqual(stopped.view.settings[0].controls[0].action, register.action)
  }

  func testReadAuthorizationCanBeCanceledAndRetried() throws {
    let app = AppCore()
    let item = Delivery(
      id: "a", camera: "X70", photo: Capture(filename: "A.JPG", capture_date: "", size: 8))
    let receipt = Receipt(item: item, saved: .now, tagged: false, assetID: "original")
    let history = app.dispatch(.history(items: [receipt])).view
    let opened = app.dispatch(.invoke(action: history.open, id: "a")).view
    let expand = try XCTUnwrap(opened.detail?.fullSize)
    let pending = app.dispatch(.invoke(action: expand.action))
    guard case .authorizeRead(let first) = pending.effects.first else {
      return XCTFail("Expected access request")
    }
    let cancel = try XCTUnwrap(pending.view.detail?.fullSize)
    let canceled = app.dispatch(.invoke(action: cancel.action))
    XCTAssertEqual(canceled.view.detail?.fullSize?.action, expand.action)
    let retry = app.dispatch(.invoke(action: expand.action))
    guard case .authorizeRead(let next) = retry.effects.first else {
      return XCTFail("Expected retry")
    }
    XCTAssertNotEqual(first, next)
    XCTAssertTrue(app.dispatch(.photoAccess(access: .full, request: first)).effects.isEmpty)
    let grant = app.dispatch(.photoAccess(access: .limited, request: next))
    guard case .fetch(let request, "original") = grant.effects.first else {
      return XCTFail("Expected fetch")
    }
    let missing = app.dispatch(
      .asset(request: request, available: false, editable: false, located: false, failure: .missing)
    )
    XCTAssertNotNil(missing.view.detail?.issue)
    XCTAssertNil(missing.view.detail?.edit)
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
    let loaded = core.dispatch(.history(items: history))
    XCTAssertEqual(loaded.view.history.first?.id, "a")
    _ = core.dispatch(.photoAccess(access: .full))
    let opened = core.dispatch(.invoke(action: "open", id: "a"))
    guard case .fetch(_, "a") = opened.effects.first else { return XCTFail("Expect first asset") }
    let next = try XCTUnwrap(opened.view.detail?.next)
    let second = core.dispatch(.invoke(action: next.action))
    guard case .cancelFetch = second.effects.first,
      case .fetch(let request, "b") = second.effects.last
    else { return XCTFail("Expect second asset") }
    XCTAssertEqual(second.view.detail?.position, "2 of 2")
    let loadedAsset = core.dispatch(
      .asset(request: request, available: true, editable: true, located: false))
    XCTAssertNil(loadedAsset.view.detail?.fullSize)
    XCTAssertEqual(loadedAsset.view.detail?.edit?.action, "editLocation")
  }
}
