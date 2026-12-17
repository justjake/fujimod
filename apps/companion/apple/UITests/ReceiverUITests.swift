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
    app.launchArguments = ["-receive", "NO", "-RemoteDiagnostics", "NO", "-camera", "X70"]
    app.launch()
    let wifi = app.buttons["Open Wi-Fi Settings"]
    XCTAssertTrue(wifi.waitForExistence(timeout: 10))
    if !wifi.isHittable { app.swipeUp() }
    wifi.tap()
    let settings = XCUIApplication(bundleIdentifier: "com.apple.Preferences")
    XCTAssertTrue(settings.wait(for: .runningForeground, timeout: 10))
    XCTAssertTrue(settings.navigationBars.firstMatch.waitForExistence(timeout: 10))
    capture("WiFiSettings")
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

  func testOneCameraWithBothConnections() {
    let app = XCUIApplication()
    app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-RemoteDiagnostics", "NO",
                           "-camera", "FUJIFILM-X70-AB12"]
    app.launch()
    let picker = app.navigationBars.buttons["Camera"].firstMatch
    XCTAssertTrue(app.staticTexts["X70"].waitForExistence(timeout: 10))
    XCTAssertTrue(picker.exists)
    capture("OneCamera")
    app.swipeUp()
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
    capture("OneCameraReview")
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
