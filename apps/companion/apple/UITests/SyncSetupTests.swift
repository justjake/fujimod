import XCTest

@MainActor final class SyncSetupTests: XCTestCase {
  private func capture(_ name: String) {
    let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    shot.name = "Companion-" + name
    shot.lifetime = .keepAlways
    add(shot)
  }

  #if targetEnvironment(simulator)
  func testNewCameraIntroduction() {
    continueAfterFailure = false
    let app = XCUIApplication()
    app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-RemoteDiagnostics", "NO",
                           "-camera", "FUJIFILM-X70-" + UUID().uuidString.prefix(4)]
    app.launch()
    let picker = app.navigationBars.buttons["Camera"].firstMatch
    XCTAssertTrue(picker.waitForExistence(timeout: 10))
    picker.tap()
    app.buttons["Add Camera"].firstMatch.tap()
    let setup = app.buttons["Set Up Fujimod Sync"]
    XCTAssertTrue(setup.waitForExistence(timeout: 6))
    setup.tap()
    XCTAssertTrue(app.buttons["Pair Camera"].waitForExistence(timeout: 6))
    XCTAssertTrue(app.staticTexts["Your iPhone is the hotspot"].exists)
    app.buttons["Pair Camera"].tap()
    XCTAssertTrue(app.textFields["Hotspot name"].waitForExistence(timeout: 6))
    XCTAssertTrue(app.buttons["Show QR Code"].exists)
  }
  #endif

  func testHotspotSetupForPairedCamera() throws {
    continueAfterFailure = false
    let app = XCUIApplication()
    app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-RemoteDiagnostics", "NO",
                           "-camera", "FUJIFILM-X70-AB12"]
    app.launch()
    let setup = app.buttons["Hotspot Setup"]
    let hotspot = app.buttons["Open Personal Hotspot Settings"]
    XCTAssertTrue(hotspot.waitForExistence(timeout: 12))
    if !hotspot.isHittable { app.swipeUp() }
    hotspot.press(forDuration: 1)
    XCTAssertTrue(app.buttons["Enable Personal Hotspot"].waitForExistence(timeout: 6))
    XCTAssertTrue(app.buttons["Restart Personal Hotspot"].exists)
    capture("HotspotCommands")
    app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.08)).tap()
    // SwiftUI materializes the Sync section below the Wi-Fi controls on scroll.
    if !setup.exists { app.swipeUp() }
    XCTAssertTrue(setup.waitForExistence(timeout: 6))
    if !setup.isHittable { app.swipeUp() }
    setup.tap()
    XCTAssertTrue(app.navigationBars["Hotspot Setup"].waitForExistence(timeout: 5))
    let location = app.buttons["Enable Geotagging"]
    let enabled = app.staticTexts["Geolocation On"]
    let manual = app.buttons["Open Personal Hotspot Settings"]
    XCTAssertTrue(location.exists || enabled.exists)
    XCTAssertLessThan((location.exists ? location : enabled).frame.maxY, manual.frame.minY)
    capture("HotspotSetup")
    app.buttons["When Fujimod Opens"].tap()
    XCTAssertTrue(app.buttons["Add Shortcut"].waitForExistence(timeout: 6))
    XCTAssertTrue(app.staticTexts["1. Add Fujimod iPhone if it isn’t already installed."].exists)
    XCTAssertTrue(app.staticTexts["3. Add a Text action containing enable, then Run Shortcut → Fujimod iPhone with that text as input."].exists)
    capture("HotspotAutomation")
    let watch = app.buttons["Watch Video Guide"]
    if watch.exists {
      watch.tap()
      XCTAssertTrue(app.navigationBars["Video Guide"].waitForExistence(timeout: 6))
      let player = app.descendants(matching: .any)["HotspotGuidePlayer"].firstMatch
      XCTAssertTrue(player.waitForExistence(timeout: 8))
      capture("Guide")
      app.navigationBars["Video Guide"].buttons["Done"].tap()
    } else {
      XCTAssertTrue(app.buttons["Add with Video Guide"].exists)
    }
    app.buttons["Add Shortcut"].tap()
    let shortcuts = XCUIApplication(bundleIdentifier: "com.apple.shortcuts")
    XCTAssertTrue(shortcuts.wait(for: .runningForeground, timeout: 30))
    XCTAssertTrue(shortcuts.staticTexts["Fujimod iPhone"].firstMatch.waitForExistence(timeout: 20))
    XCTAssertTrue(shortcuts.buttons["Add Shortcut"].waitForExistence(timeout: 10))
    capture("HotspotAutomationImport")
  }
}
