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
      let neighbor = app.buttons.matching(NSPredicate(format: "label CONTAINS 'DSCF0002'"))
        .firstMatch
      XCTAssertTrue(neighbor.waitForExistence(timeout: 5))
      XCTAssertTrue(neighbor.isEnabled)
      if !photo.isHittable { app.swipeUp() }
      capture("RemoteReview")
      photo.tap()
      let flag = app.buttons["Flag"]
      XCTAssertTrue(flag.waitForExistence(timeout: 6))
      app.buttons["4 stars"].tap()
      flag.tap()
      XCTAssertTrue(flag.wait(for: \.isSelected, toEqual: true, timeout: 5))
      capture("RemoteFrame")
      app.navigationBars.buttons.element(boundBy: 0).tap()
      app.buttons["More actions"].tap()
      XCTAssertTrue(app.buttons["Done"].waitForExistence(timeout: 3))
      Thread.sleep(forTimeInterval: 0.5)
      capture("RemoteDrawer")
      app.buttons["Collapse"].tap()
      app.buttons["selectPhotos"].tap()
      photo.tap()
      let download = app.buttons["Import 1"]
      XCTAssertTrue(download.waitForExistence(timeout: 5))
      capture("RemoteSelection")
      download.tap()
      XCTAssertTrue(download.waitForNonExistence(timeout: 15))
      XCTAssertTrue(photo.waitForExistence(timeout: 15))
      XCTAssertEqual(photo.value as? String, "Saved")
      capture("RemoteImport")
      app.buttons["More actions"].tap()
      XCTAssertTrue(app.buttons["Done"].waitForExistence(timeout: 3))
      app.buttons["Done"].tap()
      XCTAssertTrue(app.staticTexts["Import complete"].waitForExistence(timeout: 15))
      app.terminate()
      // Allow the peer to bring up the access point again.
      Thread.sleep(forTimeInterval: 6)
      app.launch()
      XCTAssertTrue(review.waitForExistence(timeout: 10))
      if !review.isSelected { review.tap() }
      XCTAssertTrue(photo.waitForExistence(timeout: 24))
      XCTAssertEqual(photo.value as? String, "Saved")
      XCTAssertTrue(neighbor.waitForExistence(timeout: 5))
      XCTAssertTrue(neighbor.isEnabled)
      app.buttons["Flagged"].tap()
      XCTAssertTrue(photo.waitForExistence(timeout: 4))
      XCTAssertFalse(neighbor.exists)
      capture("RemoteSaved")
      app.buttons["More actions"].tap()
      XCTAssertTrue(app.buttons["Done"].waitForExistence(timeout: 3))
      app.buttons["Done"].tap()
      XCTAssertTrue(app.staticTexts["Browsing finished"].waitForExistence(timeout: 12))
    }

    func testReviewAfterConnecting() throws {
      let app = XCUIApplication()
      app.launchArguments = [
        "-LiveTestPeer", "YES", "-receive", "YES", "-RemoteDiagnostics", "NO",
        "-camera", "FUJIFILM-X70-TEST", "-PCImportAutomatically", "NO",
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
      app.buttons["selectPhotos"].tap()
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
