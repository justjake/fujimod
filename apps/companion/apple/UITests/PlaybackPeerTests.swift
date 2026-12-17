#if COMPANION_PLAYBACK_PEER && targetEnvironment(simulator)
import XCTest

// Run with the camera example in gallery mode, offering four new JPEGs
// after the simulator reports Listening. This test owns the discovery ports.
@MainActor final class PlaybackPeerTests: XCTestCase {
  // Launch alongside the ignored x70_companion_review_peer firmware test.
  func testStockCameraRemote() throws {
    let app = XCUIApplication()
    app.launchArguments = [
      "-CameraRemotePeer", "YES", "-receive", "YES", "-RemoteDiagnostics", "NO",
      "-PCImportAutomatically", "NO", "-ShowTab", "2",
    ]
    app.launch()
    let review = app.tabBars.buttons["Review"].firstMatch
    XCTAssertTrue(review.waitForExistence(timeout: 10))
    if !review.isSelected { review.tap() }
    let photo = app.buttons.matching(NSPredicate(format: "label CONTAINS 'DSCF0001'")).firstMatch
    guard photo.waitForExistence(timeout: 24) else {
      capture("RemoteConnection")
      return XCTFail("Missing Camera Remote photo")
    }
    let neighbor = app.buttons.matching(NSPredicate(format: "label CONTAINS 'DSCF0002'")).firstMatch
    XCTAssertTrue(neighbor.waitForExistence(timeout: 5))
    XCTAssertTrue(neighbor.isEnabled)
    capture("RemoteReview")
    photo.tap()
    let download = app.buttons["Import 1"]
    XCTAssertTrue(download.waitForExistence(timeout: 5))
    capture("RemoteSelection")
    download.tap()
    XCTAssertTrue(download.waitForNonExistence(timeout: 15))
    XCTAssertTrue(photo.waitForExistence(timeout: 15))
    XCTAssertFalse(photo.isEnabled)
    capture("RemoteImport")
    app.buttons["Done"].tap()
    XCTAssertTrue(app.staticTexts["Import complete"].waitForExistence(timeout: 15))
    app.terminate()
    // Allow the peer to bring up the access point again.
    Thread.sleep(forTimeInterval: 6)
    app.launch()
    XCTAssertTrue(review.waitForExistence(timeout: 10))
    if !review.isSelected { review.tap() }
    XCTAssertTrue(photo.waitForExistence(timeout: 24))
    XCTAssertFalse(photo.isEnabled)
    XCTAssertTrue(neighbor.waitForExistence(timeout: 5))
    XCTAssertTrue(neighbor.isEnabled)
    capture("RemoteSaved")
    app.buttons["Done"].tap()
    XCTAssertTrue(app.staticTexts["Browsing finished"].waitForExistence(timeout: 12))
  }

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
