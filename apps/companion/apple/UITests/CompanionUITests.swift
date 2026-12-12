import XCTest

@MainActor final class CompanionUITests: XCTestCase {
  private func launch() -> XCUIApplication {
    continueAfterFailure = false
    let app = XCUIApplication()
    app.launchArguments = [
      "-receive", "NO", "-Register", "NO", "-Geotag", "NO", "-ShowTab", "1",
      "-ShowPhoto", "NO", "-ShowImported", "YES",
    ]
    app.launch()
    return app
  }

  func testPhotoSourcesAndSettings() {
    let app = launch()
    let camera = app.segmentedControls.buttons["On Camera"]
    XCTAssertTrue(camera.waitForExistence(timeout: 8))
    camera.tap()
    XCTAssertTrue(camera.isSelected)
    let imported = app.segmentedControls.buttons["Imported"]
    imported.tap()
    XCTAssertTrue(imported.isSelected)
    app.buttons["Settings"].firstMatch.tap()
    XCTAssertTrue(app.navigationBars["Camera Settings"].waitForExistence(timeout: 3))
    XCTAssertTrue(app.buttons["Register camera"].isEnabled)
    XCTAssertFalse(app.buttons["Transfer while shooting"].isEnabled)
  }

  func testCancelPendingPhotoRequest() throws {
    let app = launch()
    let first = app.buttons.matching(identifier: "importedPhoto").firstMatch
    try XCTSkipUnless(
      first.waitForExistence(timeout: 5), "Import a JPEG with the local camera peer.")
    first.tap()
    let expand = app.buttons["View full size"]
    try XCTSkipUnless(expand.waitForExistence(timeout: 3), "Requires an add-only Photos session.")
    expand.tap()
    let cancel = app.buttons["Cancel loading"]
    XCTAssertTrue(cancel.waitForExistence(timeout: 3))
    cancel.tap()
    XCTAssertTrue(expand.waitForExistence(timeout: 3))
    app.buttons["Info"].tap()
    XCTAssertTrue(app.staticTexts["Geotag at import"].waitForExistence(timeout: 3))
  }

  func testFullSizePhotoAndLocationEditor() throws {
    let app = launch()
    let first = app.buttons.matching(identifier: "importedPhoto").firstMatch
    try XCTSkipUnless(
      first.waitForExistence(timeout: 5), "Import a JPEG with the local camera peer.")
    first.tap()
    let expand = app.buttons["View full size"]
    if expand.waitForExistence(timeout: 2), expand.isEnabled {
      expand.tap()
    }
    let edit = app.buttons.matching(
      NSPredicate(format: "label IN %@", ["Add location", "Adjust location"])
    ).firstMatch
    XCTAssertTrue(edit.waitForExistence(timeout: 10))
    edit.tap()
    XCTAssertTrue(app.navigationBars["Photo location"].waitForExistence(timeout: 4))
    app.buttons["Cancel"].tap()
    XCTAssertTrue(edit.waitForExistence(timeout: 4))
  }

  func testBrowseImportedOriginals() throws {
    let app = launch()
    let photos = app.buttons.matching(identifier: "importedPhoto")
    try XCTSkipUnless(
      photos.element(boundBy: 1).waitForExistence(timeout: 5),
      "Import two photos with the local camera peer to exercise the viewer.")
    photos.firstMatch.tap()
    let position = app.staticTexts["photoPosition"]
    XCTAssertTrue(position.waitForExistence(timeout: 4))
    XCTAssertTrue(position.label.hasPrefix("1 of "))
    app.buttons["Next photo"].tap()
    XCTAssertTrue(position.label.hasPrefix("2 of "))
    app.buttons.matching(identifier: "filmstripPhoto").firstMatch.tap()
    XCTAssertTrue(position.label.hasPrefix("1 of "))
    app.swipeLeft()
    XCTAssertTrue(position.label.hasPrefix("2 of "))
    app.buttons["Info"].tap()
    XCTAssertTrue(app.staticTexts["Geotag at import"].waitForExistence(timeout: 3))
    app.navigationBars.buttons["Photos"].tap()
    XCTAssertTrue(photos.firstMatch.waitForExistence(timeout: 3))
  }
}
