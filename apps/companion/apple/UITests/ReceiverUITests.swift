import XCTest

@MainActor final class ReceiverUITests: XCTestCase {
  private func capture(_ name: String) {
    let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    attachment.name = "Receiver-" + name
    attachment.lifetime = .keepAlways
    add(attachment)
  }

  func testOpenWiFiSettings() {
    let app = XCUIApplication()
    app.launchArguments = ["-receive", "NO", "-RemoteDiagnostics", "NO", "-camera", "X70", "-Fujimod iPhone.run", "NO"]
    app.launch()
    let wifi = app.buttons["Open Wi-Fi Settings"]
    XCTAssertTrue(wifi.waitForExistence(timeout: 10))
    if !wifi.isHittable { app.swipeUp() }
    wifi.tap()
    let setup = app.alerts["Fujimod iPhone"]
    XCTAssertTrue(setup.waitForExistence(timeout: 10))
    XCTAssertTrue(setup.buttons["Run Shortcut"].exists)
    capture("WiFiSettings")
    setup.buttons["Add Shortcut"].tap()
    let shortcuts = XCUIApplication(bundleIdentifier: "com.apple.shortcuts")
    XCTAssertTrue(shortcuts.wait(for: .runningForeground, timeout: 30))
    XCTAssertTrue(shortcuts.staticTexts["Fujimod iPhone"].firstMatch.waitForExistence(timeout: 20))
    XCTAssertTrue(shortcuts.buttons["Add Shortcut"].waitForExistence(timeout: 10))
    capture("WiFiImport")
  }

  func testMissingWiFiShortcut() {
    let app = XCUIApplication()
    let id = UUID().uuidString
    let name = "Fujimod iPhone"
    app.launchArguments = ["-receive", "NO", "-camera", "X70", "-" + name + ".run", id, "-" + name + ".command", "wifi"]
    app.open(URL(string: "fujimod://shortcut-error/\(id)?errorDomain=NSCocoaErrorDomain&errorCode=4")!)
    let recovery = app.alerts[name]
    XCTAssertTrue(recovery.waitForExistence(timeout: 10))
    XCTAssertTrue(recovery.buttons["Try Again"].exists)
    XCTAssertTrue(recovery.buttons["Add Shortcut"].exists)
    capture("WiFiRecovery")
    recovery.buttons["Cancel"].tap()
  }

  func testGeolocation() {
    let app = XCUIApplication()
    app.launchArguments = ["-receive", "NO", "-RemoteDiagnostics", "NO", "-camera", "X70"]
    app.launch()
    let modes = app.buttons.matching(NSPredicate(format: "label CONTAINS 'Geolocation'")).firstMatch
    XCTAssertTrue(app.navigationBars["Camera"].waitForExistence(timeout: 10))
    XCTAssertTrue(modes.wait(for: \.isHittable, toEqual: true, timeout: 4))
    let wifi = app.buttons["Open Personal Hotspot Settings"]
    XCTAssertTrue(wifi.exists)
    XCTAssertLessThan(modes.frame.maxY, wifi.frame.minY)
    let backgroundNote = app.staticTexts.matching(
      NSPredicate(format: "label CONTAINS 'Fujimod listen for photos' AND label CONTAINS 'background' AND label CONTAINS 'screen is locked'")
    ).firstMatch
    XCTAssertTrue(backgroundNote.exists)
    capture("Geolocation")
    modes.tap()
    XCTAssertTrue(app.buttons["Both"].waitForExistence(timeout: 4))
    XCTAssertTrue(app.buttons["Record and Tag Later"].exists)
    capture("GeolocationModes")
    app.buttons["Push to Camera"].tap()
    let permission = XCUIApplication(bundleIdentifier: "com.apple.springboard")
      .buttons["Allow While Using App"]
    if permission.waitForExistence(timeout: 3) { permission.tap() }
    let accuracy = app.buttons.matching(NSPredicate(format: "label CONTAINS 'Location Accuracy'")).firstMatch
    XCTAssertTrue(accuracy.waitForExistence(timeout: 4))
    XCTAssertFalse(app.buttons["Send Location to X70"].exists)
    XCTAssertTrue(backgroundNote.exists)
    capture("GeolocationPush")
    accuracy.tap()
    XCTAssertTrue(app.buttons["High Accuracy"].waitForExistence(timeout: 4))
    capture("GeolocationAccuracy")
    app.buttons["Battery Saver"].tap()
    XCTAssertTrue(app.buttons["High Accuracy"].waitForNonExistence(timeout: 4))
    XCTAssertTrue(modes.wait(for: \.isHittable, toEqual: true, timeout: 4))
    modes.tap()
    XCTAssertTrue(app.buttons["Off"].waitForExistence(timeout: 4))
    app.buttons["Off"].tap()
    XCTAssertTrue(accuracy.waitForNonExistence(timeout: 4))
  }

  func testNetworkAndCameraName() throws {
    let app = XCUIApplication()
    app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-RemoteDiagnostics", "NO",
                           "-camera", "FUJIFILM-X70-AB12"]
    app.launch()
    XCTAssertTrue(app.staticTexts["X70"].waitForExistence(timeout: 10))
    let edit = app.buttons["Edit Camera Name"]
    XCTAssertTrue(edit.waitForExistence(timeout: 10))
    XCTAssertTrue(app.buttons["Open Wi-Fi Settings"].exists)
    XCTAssertTrue(app.buttons["Open Personal Hotspot Settings"].exists)
    edit.tap()
    let field = app.alerts.textFields.firstMatch
    XCTAssertTrue(field.waitForExistence(timeout: 4))
    let initial = try XCTUnwrap(field.value as? String)
    XCTAssertEqual(initial, "X70")
    capture("Rename")
    field.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5)).tap()
    field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: initial.count))
    field.typeText("Pocket")
    XCTAssertEqual(field.value as? String, "Pocket")
    let alert = app.alerts["Camera Name"]
    // Finish text editing before hitting a button while the keyboard is moving.
    alert.staticTexts["Camera Name"].tap()
    let save = alert.buttons["Save"]
    XCTAssertTrue(save.wait(for: \.isHittable, toEqual: true, timeout: 4))
    save.tap()
    XCTAssertTrue(alert.waitForNonExistence(timeout: 4))
    XCTAssertTrue(app.staticTexts["Pocket"].waitForExistence(timeout: 4))
    app.terminate()
    app.launch()
    XCTAssertTrue(app.staticTexts["Pocket"].waitForExistence(timeout: 10))
    capture("Renamed")
    edit.tap()
    app.alerts.buttons["Use Default Name"].tap()
    XCTAssertTrue(app.staticTexts["X70"].waitForExistence(timeout: 4))
    let check = app.buttons["Check Camera Connection"]
    for _ in 0..<3 where !check.isHittable { app.swipeUp() }
    XCTAssertTrue(check.isHittable)
    XCTAssertFalse(app.buttons["Scan QR Code"].exists)
    capture("Remote")
  }

  private func showConnections(_ app: XCUIApplication) {
    // Keep both section headers below the navigation bar, even on tall phones.
    let start = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.79))
    let end = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.15))
    start.press(forDuration: 0.05, thenDragTo: end, withVelocity: .slow, thenHoldForDuration: 0.3)
  }

  func testOneCameraWithBothConnections() {
    let app = XCUIApplication()
    app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-RemoteDiagnostics", "NO",
                           "-camera", "FUJIFILM-X70-AB12"]
    app.launch()
    let picker = app.navigationBars.buttons["Camera"].firstMatch
    XCTAssertTrue(app.staticTexts["X70"].waitForExistence(timeout: 10))
    XCTAssertTrue(picker.exists)
    let name = picker.value as? String
    XCTAssertEqual(name, "X70")
    let leftEdge = picker.frame.minX
    XCTAssertLessThan(leftEdge, app.frame.width * 0.1)
    capture("OneCamera")
    showConnections(app)
    XCTAssertTrue(app.buttons["Check Camera Connection"].waitForExistence(timeout: 4))
    XCTAssertFalse(app.buttons["Separate Cameras"].exists)
    capture("OneCameraPlayback")
    app.terminate()
    app.launch()
    XCTAssertTrue(app.staticTexts["X70"].waitForExistence(timeout: 10))
    XCTAssertTrue(picker.exists)
    app.tabBars.buttons["Review"].firstMatch.tap()
    XCTAssertTrue(app.staticTexts["Receiving paused"].waitForExistence(timeout: 4))
    XCTAssertTrue(picker.exists)
    XCTAssertEqual(picker.value as? String, name)
    XCTAssertEqual(picker.frame.minX, leftEdge, accuracy: 5)
    capture("OneCameraReview")
  }

  #if targetEnvironment(simulator)
  func testHotspotDestination() throws {
    let app = XCUIApplication()
    app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-RemoteDiagnostics", "NO",
                           "-camera", "FUJIFILM-X70-AB12"]
    let destination = app.textFields["Destination Name"]
    let address = app.textFields["Camera IP"]
    func expectDefaults() {
      XCTAssertTrue(destination.waitForExistence(timeout: 5))
      XCTAssertEqual(destination.placeholderValue, "Studio-WiFi")
      XCTAssertEqual(address.placeholderValue, "Automatic")
      // XCTest exposes the prompt as the accessibility value of an empty field.
      XCTAssertEqual(destination.value as? String, destination.placeholderValue)
      XCTAssertEqual(address.value as? String, address.placeholderValue)
    }
    func expect(_ field: XCUIElement, _ text: String) {
      let match = NSPredicate(format: "value == %@", text)
      XCTAssertTrue(app.textFields.matching(match).firstMatch.waitForExistence(timeout: 5))
      XCTAssertEqual(field.value as? String, text)
    }
    func clear(_ field: XCUIElement, _ text: String) {
      field.coordinate(withNormalizedOffset: CGVector(dx: 0.98, dy: 0.5)).tap()
      field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: text.count))
    }
    func launch() {
      app.launch()
      XCTAssertTrue(app.staticTexts["X70"].waitForExistence(timeout: 10))
      showConnections(app)
    }
    launch()
    app.buttons["Show Pairing QR Code"].tap()
    let edit = app.buttons["Edit Hotspot"]
    if edit.waitForExistence(timeout: 2) { edit.tap() }
    let hotspot = app.textFields["Hotspot name"]
    XCTAssertTrue(hotspot.waitForExistence(timeout: 4))
    if hotspot.value as? String != "Studio WiFi" {
      hotspot.tap()
      hotspot.typeText("Studio WiFi")
      app.textFields["Password"].tap()
      app.textFields["Password"].typeText("testonly")
    }
    app.buttons["Show QR Code"].tap()
    XCTAssertTrue(edit.waitForExistence(timeout: 4))
    app.buttons["Done"].firstMatch.tap()
    expectDefaults()
    capture("HotspotDestination")
    destination.tap()
    destination.typeText("Photo Desk")
    expect(destination, "Photo Desk")
    XCTAssertFalse(app.alerts.firstMatch.exists)
    capture("EditDestination")
    address.tap()
    expect(destination, "Photo-Desk")
    address.typeText("192.168.1.6")
    expect(address, "192.168.1.6")
    capture("EditIP")
    address.typeText("\n")
    XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 5))
    app.terminate()
    launch()
    expect(destination, "Photo-Desk")
    expect(address, "192.168.1.6")
    capture("SavedSettings")
    clear(address, "192.168.1.6")
    clear(destination, "Photo-Desk")
    destination.typeText("\n")
    XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 5))
    app.terminate()
    launch()
    expectDefaults()
  }
  #endif

  func testMovePairingAndForget() {
    let app = XCUIApplication()
    let registration = "FUJIFILM-X70-" + UUID().uuidString.prefix(4)
    app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-RemoteDiagnostics", "NO",
                           "-camera", registration]
    let sync = app.buttons["Fujimod Sync Options"]
    let playback = app.buttons["PC Auto Save Options"]
    let move = app.buttons["Move to Camera"]
    app.launch()
    XCTAssertTrue(app.staticTexts["X70"].waitForExistence(timeout: 10))
    showConnections(app)
    XCTAssertTrue(playback.waitForExistence(timeout: 4))
    XCTAssertFalse(app.buttons["Camera Remote / XApp Options"].exists)
    XCTAssertFalse(app.buttons["Forget"].exists)
    sync.tap()
    XCTAssertTrue(move.waitForExistence(timeout: 4))
    capture("Options")
    move.tap()
    app.buttons["New Camera"].tap()
    XCTAssertTrue(playback.waitForNonExistence(timeout: 4))
    app.terminate()
    app.launch()
    XCTAssertTrue(app.buttons["Resume"].waitForExistence(timeout: 10))
    showConnections(app)
    XCTAssertTrue(sync.waitForExistence(timeout: 4))
    XCTAssertFalse(playback.exists)
    sync.tap()
    move.tap()
    let original = app.buttons["X70"].firstMatch
    XCTAssertTrue(original.waitForExistence(timeout: 4))
    capture("Move")
    original.tap()
    XCTAssertTrue(playback.waitForExistence(timeout: 4))
    playback.tap()
    app.buttons["Forget Pairing"].tap()
    let forget = app.buttons["Forget"]
    XCTAssertTrue(forget.waitForExistence(timeout: 4))
    capture("Confirm")
    forget.tap()
    XCTAssertTrue(playback.waitForNonExistence(timeout: 4))
    XCTAssertTrue(sync.exists)
  }

  func testCameraSelection() {
    let app = XCUIApplication()
    app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-RemoteDiagnostics", "NO",
                           "-camera", "X70"]
    app.launch()
    let picker = app.navigationBars.buttons["Camera"].firstMatch
    XCTAssertTrue(picker.waitForExistence(timeout: 10))
    XCTAssertTrue(app.staticTexts["X70"].exists)
    picker.tap()
    let add = app.buttons["Add Camera"].firstMatch
    XCTAssertTrue(add.waitForExistence(timeout: 4))
    capture("Picker")
    add.tap()
    let body = app.buttons["Choose Camera Body"]
    XCTAssertTrue(body.waitForExistence(timeout: 4))
    XCTAssertTrue(app.staticTexts["X70"].waitForNonExistence(timeout: 4))
    XCTAssertEqual(body.value as? String, "Automatic")
    capture("Generic")
    body.tap()
    let search = app.searchFields.firstMatch
    XCTAssertTrue(search.waitForExistence(timeout: 4))
    capture("Bodies")
    search.tap()
    search.typeText("x100")
    let model = app.buttons["Body-X100VI"].firstMatch
    XCTAssertTrue(model.waitForExistence(timeout: 4))
    XCTAssertTrue(app.buttons["Body-X70"].waitForNonExistence(timeout: 4))
    capture("Search")
    model.tap()
    XCTAssertTrue(app.staticTexts["X100VI"].waitForExistence(timeout: 4))
    app.terminate()
    app.launch()
    XCTAssertTrue(app.staticTexts["X100VI"].waitForExistence(timeout: 10))
    capture("Selected")
    picker.tap()
    let other = app.buttons["X70"].firstMatch
    XCTAssertTrue(other.waitForExistence(timeout: 4))
    capture("Multiple")
    other.tap()
    XCTAssertTrue(app.staticTexts["X70"].waitForExistence(timeout: 4))
    XCTAssertTrue(app.buttons["Resume"].exists)
    app.tabBars.buttons["Review"].firstMatch.tap()
    XCTAssertTrue(app.staticTexts["Receiving paused"].waitForExistence(timeout: 4))
    XCTAssertTrue(app.buttons["Resume"].exists)
    capture("ReviewPaused")
  }
}
