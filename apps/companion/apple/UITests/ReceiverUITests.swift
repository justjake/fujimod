import XCTest

@MainActor final class ReceiverUITests: XCTestCase {
  private func capture(_ name: String) {
    let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    attachment.name = "Receiver-" + name
    attachment.lifetime = .keepAlways
    add(attachment)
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
