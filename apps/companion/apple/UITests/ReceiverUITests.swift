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
    XCTAssertTrue(modes.waitForExistence(timeout: 10))
    let backgroundNote = app.staticTexts.matching(
      NSPredicate(format: "label CONTAINS 'Record for Import or Both' AND label CONTAINS 'keep listening for photos' AND label CONTAINS 'screen is locked'")
    ).firstMatch
    XCTAssertTrue(backgroundNote.exists)
    capture("Geolocation")
    modes.tap()
    XCTAssertTrue(app.buttons["Both"].waitForExistence(timeout: 4))
    XCTAssertTrue(app.buttons["Record for Import"].exists)
    capture("GeolocationModes")
    app.buttons["Push to Camera"].tap()
    app.swipeUp()
    let send = app.buttons["Send Location to X70"]
    XCTAssertTrue(send.waitForExistence(timeout: 4))
    XCTAssertTrue(send.isEnabled)
    XCTAssertTrue(backgroundNote.exists)
    capture("GeolocationPush")
    app.buttons.matching(NSPredicate(format: "label CONTAINS 'Location Accuracy'")).firstMatch.tap()
    XCTAssertTrue(app.buttons["High Accuracy"].waitForExistence(timeout: 4))
    capture("GeolocationAccuracy")
    app.buttons["Battery Saver"].tap()
    modes.tap()
    app.buttons["Off"].tap()
    XCTAssertTrue(send.waitForNonExistence(timeout: 4))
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
