#if COMPANION_PLAYBACK_PEER && targetEnvironment(simulator)
import XCTest

// Run with the camera example in gallery mode, offering four new JPEGs
// after the simulator reports Listening. This test owns the discovery ports.
@MainActor final class PlaybackPeerTests: XCTestCase {
  func testReviewAfterConnecting() throws {
    let app = XCUIApplication()
    app.launchArguments = [
      "-LiveTestPeer", "YES", "-receive", "YES", "-RemoteDiagnostics", "NO",
      "-camera", "FUJIFILM-X70-TEST", "-PCImportAutomatically", "NO"
    ]
    app.launch()
    let review = app.buttons["Review Photos"]
    XCTAssertTrue(review.waitForExistence(timeout: 45))
    XCTAssertTrue(app.buttons["Import All New"].exists)
    capture("Connected")
    app.tabBars.buttons["Review"].firstMatch.tap()
    let last = app.buttons.matching(NSPredicate(format: "label CONTAINS 'DSCF0001'")).firstMatch
    XCTAssertTrue(last.waitForExistence(timeout: 12))
    capture("Review")
    last.tap()
    let download = app.buttons["Import 1"]
    XCTAssertTrue(download.waitForExistence(timeout: 4))
    capture("Selection")
    download.tap()
    XCTAssertTrue(download.waitForNonExistence(timeout: 10))
    app.tabBars.buttons["Camera"].firstMatch.tap()
    XCTAssertTrue(app.staticTexts["Import complete"].waitForExistence(timeout: 12))
    app.swipeUp()
    let automatic = app.switches["Automatically Import New Photos"].firstMatch
    if !automatic.isHittable { app.swipeUp() }
    XCTAssertTrue(automatic.exists)
    capture("Settings")
  }

  private func capture(_ name: String) {
    let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    shot.name = "Playback-" + name
    shot.lifetime = .keepAlways
    add(shot)
  }
}
#endif
