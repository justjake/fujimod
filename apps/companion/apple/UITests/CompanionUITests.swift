import XCTest

@MainActor final class CompanionUITests: XCTestCase {
  private func capture(_ name: String) {
    let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    attachment.name = "Companion-" + name
    attachment.lifetime = .keepAlways
    add(attachment)
  }

  func testStudioApplyAndClear() {
    let app = XCUIApplication()
    app.launchArguments = ["-Studio", "success"]
    app.launch()
    let apply = app.buttons["Set as Current"].firstMatch
    XCTAssertTrue(apply.waitForExistence(timeout: 10))
    apply.tap()
    let clear = app.buttons["Unselect"].firstMatch
    XCTAssertTrue(clear.waitForExistence(timeout: 5))
    capture("Applied")
    clear.tap()
    XCTAssertTrue(apply.waitForExistence(timeout: 5))
  }

  func testTimeoutRecovery() {
    let app = XCUIApplication()
    app.launchArguments = ["-Studio", "timeout"]
    app.launch()
    let apply = app.buttons["Set as Current"].firstMatch
    XCTAssertTrue(apply.waitForExistence(timeout: 10))
    apply.tap()
    let refresh = app.buttons["Refresh Camera"].firstMatch
    XCTAssertTrue(refresh.waitForExistence(timeout: 5))
    capture("Timeout")
    refresh.tap()
    XCTAssertTrue(apply.waitForExistence(timeout: 5))
  }

  func testStudioLibraryAndFavorites() {
    let app = XCUIApplication()
    app.launchArguments = ["-Studio", "success"]
    app.launch()
    XCTAssertTrue(app.buttons["Set as Current"].firstMatch.waitForExistence(timeout: 10))
    capture("Evergreen")
    let back = app.navigationBars.buttons.element(boundBy: 0)
    back.tap()
    let filter = app.buttons["On Camera"].firstMatch
    XCTAssertTrue(filter.waitForExistence(timeout: 5))
    capture("Collection")
    filter.tap()
    XCTAssertTrue(app.staticTexts["9 settings"].firstMatch.waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["setting-1"].firstMatch.exists)
    back.tap()
    let favorite = app.buttons["C1"].firstMatch
    XCTAssertTrue(favorite.waitForExistence(timeout: 5))
    capture("Favorites")
    favorite.tap()
    let remix = app.buttons["Remix"].firstMatch
    XCTAssertTrue(remix.waitForExistence(timeout: 5))
    capture("Protected")
    remix.tap()
    XCTAssertTrue(app.textFields["remixed_by"].firstMatch.waitForExistence(timeout: 5))
    app.buttons["Cancel"].firstMatch.tap()
    XCTAssertTrue(remix.waitForExistence(timeout: 5))
    back.tap()
    XCTAssertTrue(favorite.waitForExistence(timeout: 5))
    app.buttons["C3"].firstMatch.tap()
    XCTAssertTrue(app.buttons["Edit"].firstMatch.waitForExistence(timeout: 5))
    capture("Remix")
  }

  func testOfflineLibrary() {
    let app = XCUIApplication()
    app.launchArguments = [
      "-TestRecipeLibrary", UUID().uuidString, "-ShowTab", "3", "-camera", " ", "-receive", "NO",
      "-pairedReceive", "NO",
    ]
    app.launch()
    XCTAssertTrue(app.buttons["Library"].firstMatch.waitForExistence(timeout: 10))
    app.buttons["Library"].firstMatch.tap()
    let add = app.buttons["New Custom Setting"].firstMatch
    XCTAssertTrue(add.waitForExistence(timeout: 4))
    capture("Library")
    add.tap()
    let name = app.textFields["name"].firstMatch
    XCTAssertTrue(name.waitForExistence(timeout: 5))
    capture("Editor")
    name.tap()
    name.typeText("Rain")
    app.buttons["Done"].firstMatch.tap()
    XCTAssertTrue(app.buttons["Edit"].firstMatch.waitForExistence(timeout: 5))
  }
}
