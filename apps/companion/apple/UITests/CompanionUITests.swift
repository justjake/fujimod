import XCTest

@MainActor final class CompanionUITests: XCTestCase {
  func testStudioApplyAndClear() {
    let app = XCUIApplication()
    app.launchArguments = ["-Studio", "success"]
    app.launch()
    let apply = app.buttons["Set as Current"].firstMatch
    XCTAssertTrue(apply.waitForExistence(timeout: 10))
    apply.tap()
    let clear = app.buttons["Unselect"].firstMatch
    XCTAssertTrue(clear.waitForExistence(timeout: 5))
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
    refresh.tap()
    XCTAssertTrue(apply.waitForExistence(timeout: 5))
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
    add.tap()
    let name = app.textFields["name"].firstMatch
    XCTAssertTrue(name.waitForExistence(timeout: 5))
    name.tap()
    name.typeText("Rain")
    app.buttons["Done"].firstMatch.tap()
    XCTAssertTrue(app.buttons["Edit"].firstMatch.waitForExistence(timeout: 5))
  }
}
