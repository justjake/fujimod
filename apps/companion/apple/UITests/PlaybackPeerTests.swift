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
      let all = app.buttons["Select All"]
      XCTAssertTrue(all.wait(for: \.isEnabled, toEqual: true, timeout: 40))
      XCTAssertFalse(app.buttons["Next"].exists)
      XCTAssertFalse(app.buttons["Done"].exists)
      let title = app.navigationBars["Review"]
      XCTAssertTrue(title.exists)
      capture("RemoteReview")
      photo.tap()
      let stars = app.buttons["4 stars"]
      XCTAssertTrue(stars.waitForExistence(timeout: 6))
      XCTAssertFalse(app.buttons["Flag"].exists)
      XCTAssertFalse(app.buttons["Reject"].exists)
      // The stock fixture already has four stars in its MakerNote. Tapping
      // the current rating clears it, so exercise that path when present.
      if stars.isSelected && !app.buttons["5 stars"].isSelected {
        stars.tap()
        XCTAssertTrue(stars.wait(for: \.isSelected, toEqual: false, timeout: 5))
      }
      stars.tap()
      XCTAssertTrue(stars.wait(for: \.isSelected, toEqual: true, timeout: 5))
      capture("RemoteFrame")
      app.navigationBars.buttons.element(boundBy: 0).tap()
      all.tap()
      let total = 26
      XCTAssertTrue(app.buttons["Import \(total)"].waitForExistence(timeout: 15))
      Thread.sleep(forTimeInterval: 0.5)
      XCTAssertTrue(title.exists)
      capture("RemoteAll")
      app.buttons["Delete from camera"].tap()
      XCTAssertTrue(app.alerts["Camera deletion unavailable"].waitForExistence(timeout: 5))
      capture("RemoteTrash")
      app.alerts.buttons["OK"].tap()
      app.buttons["cancelPhotoSelection"].tap()
      app.buttons["selectPhotos"].tap()
      photo.tap()
      let download = app.buttons["Import 1"]
      XCTAssertTrue(download.waitForExistence(timeout: 5))
      XCTAssertTrue(title.exists)
      capture("RemoteSelection")
      download.tap()
      XCTAssertTrue(download.waitForNonExistence(timeout: 15))
      XCTAssertTrue(photo.waitForExistence(timeout: 15))
      XCTAssertEqual(photo.value as? String, "Saved")
      capture("RemoteImport")
      let camera = app.tabBars.buttons["Camera"].firstMatch
      let record = app.tabBars.buttons["Record"].firstMatch
      record.tap()
      XCTAssertTrue(record.wait(for: \.isSelected, toEqual: true, timeout: 5))
      review.tap()
      XCTAssertTrue(photo.waitForExistence(timeout: 4))
      XCTAssertEqual(photo.value as? String, "Saved")
      func pauseReceiver() {
        camera.tap()
        XCTAssertTrue(camera.wait(for: \.isSelected, toEqual: true, timeout: 5))
        let pause = app.buttons["Pause"].firstMatch
        XCTAssertTrue(pause.waitForExistence(timeout: 5))
        pause.tap()
        XCTAssertTrue(app.buttons["Resume"].firstMatch.waitForExistence(timeout: 10))
      }
      pauseReceiver()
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
      XCTAssertTrue(all.wait(for: \.isEnabled, toEqual: true, timeout: 40))
      let rating = app.buttons["ratingFilter"]
      let last = app.buttons["DSCF0026.JPG"]
      for _ in 0..<10 where !last.exists || !last.isHittable { app.swipeUp() }
      XCTAssertTrue(last.waitForExistence(timeout: 6))
      capture("RemoteScroll")
      for _ in 0..<10 where !rating.exists || !rating.isHittable {
        app.swipeDown()
      }
      XCTAssertTrue(photo.waitForExistence(timeout: 5))
      rating.tap()
      XCTAssertTrue(app.buttons["Exactly"].waitForExistence(timeout: 4))
      capture("RemoteRatingMenu")
      app.buttons["Exactly"].tap()
      let four = app.buttons["★★★★"]
      XCTAssertTrue(four.waitForExistence(timeout: 4))
      capture("RemoteStars")
      four.tap()
      XCTAssertTrue(photo.waitForExistence(timeout: 5))
      XCTAssertEqual(rating.value as? String, "Exactly 4 stars")
      capture("RemoteFiltered")
      rating.tap()
      app.buttons["At Most"].tap()
      app.buttons["★★★"].tap()
      XCTAssertTrue(photo.waitForNonExistence(timeout: 4))
      XCTAssertEqual(rating.value as? String, "At Most 3 stars")
      rating.tap()
      app.buttons["At Least"].tap()
      four.tap()
      XCTAssertTrue(photo.waitForExistence(timeout: 4))
      XCTAssertEqual(rating.value as? String, "At Least 4 stars")
      rating.tap()
      app.buttons["Any Rating"].tap()
      app.buttons["Saved"].tap()
      XCTAssertTrue(photo.waitForExistence(timeout: 4))
      XCTAssertFalse(neighbor.exists)
      all.tap()
      XCTAssertTrue(photo.wait(for: \.isSelected, toEqual: true, timeout: 10))
      XCTAssertTrue(title.exists)
      XCTAssertEqual(all.value as? String, "1 selected")
      XCTAssertFalse(app.buttons["Import"].isEnabled)
      capture("RemoteSaved")
      app.buttons["Unsaved"].tap()
      all.tap()
      XCTAssertTrue(app.buttons["Import \(total - 1)"].waitForExistence(timeout: 15))
      capture("RemoteUnsaved")
      app.buttons["cancelPhotoSelection"].tap()
      app.buttons["All"].tap()
      pauseReceiver()
    }

    // Run with the local REC peer and queue depths 3, 2, 1, then 2, 1.
    // It refuses every deletion and cannot touch a camera or host original.
    func testImportRuns() throws {
      let app = XCUIApplication()
      app.launchArguments = [
        "-LiveTestPeer", "YES", "-receive", "YES", "-RemoteDiagnostics", "NO",
        "-camera", "FUJIFILM-X70-TEST", "-ShowTab", "0",
      ]
      app.launch()
      let keep = app.alerts.buttons["Keep Originals"].firstMatch
      guard keep.waitForExistence(timeout: 50) else {
        capture("ImportFailed")
        return XCTFail("Missing confirmation")
      }
      XCTAssertTrue(app.alerts.staticTexts["3 Photos Imported"].exists)
      capture("ImportConfirmation")
      keep.tap()
      XCTAssertTrue(app.alerts.staticTexts["2 Photos Imported"].waitForExistence(timeout: 20))
      app.alerts.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Delete from'")).firstMatch.tap()
      guard app.alerts.staticTexts.matching(NSPredicate(format: "label CONTAINS '0 of 2'"))
        .firstMatch.waitForExistence(timeout: 10) else {
        capture("UnexpectedCleanup")
        return XCTFail("Missing refusal")
      }
      capture("ImportRefusal")
      app.alerts.buttons["OK"].tap()
      app.tabBars.buttons["Review"].firstMatch.tap()
      app.buttons["Import History"].tap()
      XCTAssertTrue(app.staticTexts["3 photos"].firstMatch.waitForExistence(timeout: 5))
      XCTAssertTrue(app.staticTexts["2 photos"].firstMatch.exists)
      capture("ImportRuns")
      app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'DSCF'")).firstMatch.tap()
      XCTAssertTrue(app.buttons["Open Original"].waitForExistence(timeout: 5))
      capture("ImportDetail")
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
      let select = app.buttons["selectPhotos"]
      let close = app.buttons["cancelPhotoSelection"]
      XCTAssertTrue(select.isHittable)
      let picker = app.navigationBars.buttons["Camera"].firstMatch
      XCTAssertTrue(picker.exists)
      let leftEdge = picker.frame.minX
      XCTAssertLessThan(leftEdge, app.frame.width * 0.1)
      let rightEdge = select.frame.maxX
      XCTAssertGreaterThan(rightEdge, app.frame.width * 0.9)
      func checkActionBar(importButton: XCUIElement) {
        let all = app.buttons["Select All"]
        let trash = app.buttons["Delete from camera"]
        XCTAssertEqual(all.frame.midX, app.frame.midX, accuracy: 2)
        XCTAssertLessThan(importButton.frame.maxX, all.frame.minX)
        XCTAssertGreaterThan(trash.frame.minX, all.frame.maxX)
        XCTAssertEqual(importButton.frame.width, trash.frame.width, accuracy: 2)
      }
      checkActionBar(importButton: app.buttons["Import"])
      capture("Review")
      last.tap()
      let info = app.buttons["Photo info"]
      XCTAssertTrue(info.waitForExistence(timeout: 5))
      capture("Frame")
      app.swipeUp()
      XCTAssertTrue(info.wait(for: \.isSelected, toEqual: true, timeout: 4))
      XCTAssertTrue(app.staticTexts["Camera only"].isHittable)
      capture("Info")
      app.swipeDown()
      XCTAssertTrue(info.wait(for: \.isSelected, toEqual: false, timeout: 4))
      info.tap()
      XCTAssertTrue(info.wait(for: \.isSelected, toEqual: true, timeout: 4))
      info.tap()
      XCTAssertTrue(info.wait(for: \.isSelected, toEqual: false, timeout: 4))
      app.swipeRight()
      let neighbor = app.buttons["DSCF0002.JPG"]
      XCTAssertTrue(neighbor.wait(for: \.isSelected, toEqual: true, timeout: 4))
      capture("Neighbor")
      app.navigationBars.buttons.element(boundBy: 0).tap()
      XCTAssertTrue(select.waitForExistence(timeout: 4))
      select.tap()
      XCTAssertTrue(close.waitForExistence(timeout: 4))
      XCTAssertEqual(close.frame.maxX, rightEdge, accuracy: 5)
      XCTAssertTrue(app.navigationBars["Review"].exists)
      XCTAssertEqual(picker.frame.minX, leftEdge, accuracy: 5)
      capture("Selecting")
      last.tap()
      let download = app.buttons["Import 1"]
      XCTAssertTrue(download.waitForExistence(timeout: 4))
      close.tap()
      XCTAssertTrue(select.waitForExistence(timeout: 4))
      XCTAssertFalse(download.exists)
      select.tap()
      last.tap()
      XCTAssertTrue(download.waitForExistence(timeout: 4))
      XCTAssertEqual(picker.frame.minX, leftEdge, accuracy: 5)
      checkActionBar(importButton: download)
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
