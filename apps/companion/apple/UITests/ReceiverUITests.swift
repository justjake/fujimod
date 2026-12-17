import XCTest

@MainActor final class ReceiverUITests: XCTestCase {
  private func capture(_ name: String) {
    let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    attachment.name = "Receiver-" + name
    attachment.lifetime = .keepAlways
    add(attachment)
  }

  func testGeolocation() {
    let app = XCUIApplication()
    app.launchArguments = ["-receive", "NO", "-RemoteDiagnostics", "NO", "-camera", "X70"]
    app.launch()
    let modes = app.buttons.matching(NSPredicate(format: "label CONTAINS 'Geolocation'")).firstMatch
    XCTAssertTrue(app.navigationBars["Camera"].waitForExistence(timeout: 10))
    if !modes.isHittable { app.swipeUp() }
    XCTAssertTrue(modes.wait(for: \.isHittable, toEqual: true, timeout: 4))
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
    app.swipeUp()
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
    if !modes.isHittable { app.swipeDown() }
    XCTAssertTrue(modes.wait(for: \.isHittable, toEqual: true, timeout: 4))
    modes.tap()
    XCTAssertTrue(app.buttons["Off"].waitForExistence(timeout: 4))
    app.buttons["Off"].tap()
    XCTAssertTrue(accuracy.waitForNonExistence(timeout: 4))
  }

  func testNetworkAndCameraName() {
    let app = XCUIApplication()
    app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-RemoteDiagnostics", "NO",
                           "-camera", "FUJIFILM-X70-AB12"]
    app.launch()
    let edit = app.buttons["Edit Camera Name"]
    XCTAssertTrue(edit.waitForExistence(timeout: 10))
    XCTAssertTrue(app.buttons["Open Wi-Fi Settings"].exists)
    XCTAssertTrue(app.buttons["Open Personal Hotspot Settings"].exists)
    edit.tap()
    let field = app.alerts.textFields.firstMatch
    XCTAssertTrue(field.waitForExistence(timeout: 4))
    capture("Rename")
    field.tap()
    field.typeText(XCUIKeyboardKey.delete.rawValue + XCUIKeyboardKey.delete.rawValue
                   + XCUIKeyboardKey.delete.rawValue + "Pocket")
    app.alerts.buttons["Save"].tap()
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
    XCTAssertFalse(picker.exists)
    capture("OneCamera")
    app.swipeUp()
    let separate = app.buttons["Separate Cameras"]
    XCTAssertTrue(separate.waitForExistence(timeout: 4))
    capture("OneCameraPlayback")
    separate.tap()
    XCTAssertTrue(picker.waitForExistence(timeout: 4))
    app.terminate()
    app.launch()
    XCTAssertTrue(picker.waitForExistence(timeout: 10))
    picker.tap()
    let playback = app.buttons["FUJIFILM-X70-AB12"].firstMatch
    XCTAssertTrue(playback.waitForExistence(timeout: 4))
    capture("SeparateCameras")
    playback.tap()
    let link = app.buttons["Link to X70"]
    XCTAssertTrue(link.waitForExistence(timeout: 4))
    if !link.isHittable { app.swipeUp() }
    link.tap()
    XCTAssertTrue(picker.waitForNonExistence(timeout: 4))
    app.tabBars.buttons["Review"].firstMatch.tap()
    XCTAssertTrue(app.staticTexts["Receiving paused"].waitForExistence(timeout: 4))
    XCTAssertFalse(picker.exists)
    capture("OneCameraReview")
  }

  func testCameraSelection() {
    let app = XCUIApplication()
    app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-RemoteDiagnostics", "NO",
                           "-camera", "X100T"]
    app.launch()
    let picker = app.navigationBars.buttons["Camera"].firstMatch
    XCTAssertTrue(picker.waitForExistence(timeout: 10))
    XCTAssertTrue(app.staticTexts["X70"].exists)
    XCTAssertFalse(app.buttons["Register Camera"].exists)
    capture("Multiple")
    picker.tap()
    let other = app.buttons["X100T"].firstMatch
    XCTAssertTrue(other.waitForExistence(timeout: 4))
    capture("Picker")
    other.tap()
    XCTAssertTrue(app.staticTexts["X100T"].waitForExistence(timeout: 4))
    XCTAssertTrue(app.buttons["Resume"].exists)
    capture("Selected")
    XCTAssertFalse(app.switches["Choose Photos"].exists)
    app.tabBars.buttons["Review"].firstMatch.tap()
    XCTAssertTrue(app.staticTexts["Receiving paused"].waitForExistence(timeout: 4))
    XCTAssertTrue(app.buttons["Resume"].exists)
    capture("ReviewPaused")
  }
}
