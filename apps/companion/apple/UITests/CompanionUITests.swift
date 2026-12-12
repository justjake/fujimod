import CoreImage
import XCTest

@MainActor final class CompanionUITests: XCTestCase {
  private func launch(tab: Int = 1) -> XCUIApplication {
    continueAfterFailure = false
    let app = XCUIApplication()
    app.launchArguments = [
      "-receive", "NO", "-Register", "NO", "-Geotag", "NO", "-ShowTab", String(tab),
      "-ShowPhoto", "NO", "-ShowImported", tab == 1 ? "YES" : "NO",
    ]
    app.launch()
    return app
  }

  private func captureRecipe(_ name: String) {
    let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    attachment.name = name
    attachment.lifetime = .keepAlways
    add(attachment)
  }

  func testRecipeEditorAndShare() throws {
    continueAfterFailure = false
    let app = XCUIApplication()
    app.launchArguments = [
      "-receive", "NO", "-ShowTab", "3", "-camera", " ", "-TestRecipeLibrary", UUID().uuidString,
    ]
    app.launch()
    let create = app.buttons["New Recipe"].firstMatch
    XCTAssertTrue(create.waitForExistence(timeout: 8))
    XCTAssertFalse(app.staticTexts["C1"].exists)
    captureRecipe("LocalEmpty")
    create.tap()
    let name = app.textFields["name"]
    XCTAssertTrue(name.waitForExistence(timeout: 4))
    name.tap()
    name.typeText("Summer Light")
    app.buttons["Done"].firstMatch.tap()
    let code = app.descendants(matching: .any)["recipeQR"]
    XCTAssertTrue(code.waitForExistence(timeout: 5))
    XCTAssertTrue(app.buttons["Share JSON"].exists)
    captureRecipe("LocalDetail")
    let image = try XCTUnwrap(CIImage(image: code.screenshot().image))
    let scanner = try XCTUnwrap(CIDetector(ofType: CIDetectorTypeQRCode, context: nil))
    let feature = try XCTUnwrap(scanner.features(in: image).first as? CIQRCodeFeature)
    XCTAssertTrue(try XCTUnwrap(feature.messageString).hasPrefix("https://fujimod.com/recipe#?v1="))
    app.buttons["Edit"].firstMatch.tap()
    XCTAssertTrue(name.waitForExistence(timeout: 4))
    captureRecipe("LocalEdit")
    name.tap()
    name.typeText(" Changed")
    app.buttons["Cancel"].firstMatch.tap()
    XCTAssertTrue(code.waitForExistence(timeout: 4))
    app.terminate()
    app.launch()
    let row = app.buttons.containing(.staticText, identifier: "Summer Light").firstMatch
    XCTAssertTrue(row.waitForExistence(timeout: 6))
    captureRecipe("LocalLibrary")
    row.tap()
    XCTAssertTrue(code.waitForExistence(timeout: 4))
  }

  func testPairingCodeAndBack() throws {
    try XCTSkipUnless(
      UIDevice.current.userInterfaceIdiom == .phone, "Personal Hotspot requires iPhone.")
    let app = launch(tab: 2)
    let pair = app.buttons["Pair Camera"].firstMatch
    XCTAssertTrue(pair.waitForExistence(timeout: 6))
    pair.tap()
    let name = app.textFields["networkName"]
    XCTAssertTrue(name.waitForExistence(timeout: 6))
    let password = app.secureTextFields["networkPassword"]
    name.tap()
    name.typeText("Test Hotspot")
    password.tap()
    password.typeText("test1234")
    let show = app.buttons["Show QR Code"]
    XCTAssertTrue(show.isHittable)
    show.tap()
    let done = app.buttons["Done"]
    XCTAssertTrue(done.waitForExistence(timeout: 6))
    let code = app.descendants(matching: .any)["pairQR"]
    XCTAssertTrue(code.exists)
    let image = try XCTUnwrap(CIImage(image: code.screenshot().image))
    let scanner = try XCTUnwrap(CIDetector(ofType: CIDetectorTypeQRCode, context: nil))
    let feature = try XCTUnwrap(scanner.features(in: image).first as? CIQRCodeFeature)
    let text = try XCTUnwrap(feature.messageString)
    XCTAssertTrue(text.hasPrefix("FM1:"))
    var base64 = String(text.dropFirst(4)).replacingOccurrences(of: "-", with: "+")
      .replacingOccurrences(of: "_", with: "/")
    while base64.count % 4 != 0 { base64 += "=" }
    let bytes = try XCTUnwrap(Data(base64Encoded: base64))
    let header = Data([12]) + Data("Test Hotspot".utf8) + Data([8]) + Data("test1234".utf8)
    XCTAssertEqual(bytes.count, header.count + 32)
    XCTAssertTrue(bytes.starts(with: header))
    XCTAssertTrue(bytes.suffix(32).contains(where: { $0 != 0 }))
    app.navigationBars.buttons.element(boundBy: 0).tap()
    XCTAssertFalse(done.exists)
    XCTAssertTrue(app.buttons["Settings"].firstMatch.waitForExistence(timeout: 5))
    app.buttons["Settings"].firstMatch.tap()
    XCTAssertTrue(pair.waitForExistence(timeout: 5))
    XCTAssertTrue(pair.isEnabled)
  }

  func testPairedReceiverHasSeparateStatusAndStop() {
    continueAfterFailure = false
    let app = XCUIApplication()
    app.launchArguments = [
      "-LiveTestPeer", "YES", "-receive", "YES", "-Geotag", "NO", "-ShowTab", "0",
    ]
    app.launch()
    let action = app.buttons["receiverAction"]
    let status = app.staticTexts["receiverStatus"]
    XCTAssertTrue(status.waitForExistence(timeout: 7))
    XCTAssertTrue(status.label.contains("Keep app open"))
    status.tap()
    XCTAssertEqual(action.label, "Stop")
    action.tap()
    XCTAssertTrue(
      app.buttons.matching(NSPredicate(format: "label == 'Start receiving'"))
        .firstMatch.waitForExistence(timeout: 5))
    action.tap()
    XCTAssertTrue(status.waitForExistence(timeout: 3))
    XCTAssertEqual(action.label, "Stop")
  }

  func testCameraOpensLatestPhotoAndAllImports() throws {
    let app = launch(tab: 0)
    let latest = app.buttons["latestImport"]
    try XCTSkipUnless(
      latest.waitForExistence(timeout: 7), "Import a JPEG from the registered camera.")
    latest.tap()
    XCTAssertTrue(app.staticTexts["photoPosition"].waitForExistence(timeout: 6))
    app.navigationBars.buttons.element(boundBy: 0).tap()
    let all = app.buttons["All imports"]
    XCTAssertTrue(all.waitForExistence(timeout: 5))
    all.tap()
    XCTAssertTrue(
      app.buttons.matching(identifier: "importedPhoto").firstMatch.waitForExistence(timeout: 6))
    XCTAssertTrue(app.segmentedControls.buttons["Imported"].isSelected)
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
    XCTAssertTrue(
      app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Geotag at import"))
        .firstMatch.waitForExistence(timeout: 3))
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
    XCTAssertTrue(app.navigationBars["Photo location"].waitForExistence(timeout: 6))
    XCTAssertFalse(app.buttons["Save"].isEnabled)
    capture("Location")
    app.buttons["Cancel"].tap()
    XCTAssertTrue(edit.waitForExistence(timeout: 4))
  }

  #if targetEnvironment(simulator)
    func testUnregisteredCameraAndPairingHaveNoAssumedModel() throws {
      try XCTSkipUnless(UIDevice.current.userInterfaceIdiom == .phone)
      let app = XCUIApplication()
      // Override any stock registration remembered by the loopback test.
      app.launchArguments = ["-camera", "", "-receive", "NO", "-ShowTab", "0"]
      app.launch()
      let pair = app.buttons["receiverAction"]
      XCTAssertTrue(pair.waitForExistence(timeout: 7))
      XCTAssertEqual(pair.label, "Pair Camera")
      let model = app.staticTexts.matching(
        NSPredicate(format: "label CONTAINS 'X70' OR label CONTAINS 'X100T'"))
      XCTAssertEqual(model.count, 0)
      XCTAssertFalse(app.buttons["latestImport"].exists)
      pair.tap()
      XCTAssertTrue(app.textFields["networkName"].waitForExistence(timeout: 6))
      XCTAssertEqual(model.count, 0)
    }

    func testReleaseInterruptedTestPeerOffer() throws {
      let app = XCUIApplication()
      app.launchArguments = ["-LiveTestPeer", "YES", "-receive", "NO", "-ShowTab", "0"]
      app.launch()
      let retry = app.buttons.matching(NSPredicate(format: "label == 'Allow Reimport'"))
      try XCTSkipUnless(
        retry.firstMatch.waitForExistence(timeout: 6) && retry.count == 1
          && app.staticTexts["DSCF8181.JPG"].exists,
        "Requires one interrupted DSCF8181.JPG offer from the simulator peer.")
      retry.element.tap()
      XCTAssertTrue(retry.firstMatch.waitForNonExistence(timeout: 6))
      XCTAssertTrue(app.buttons["receiverAction"].exists)
    }

    func testLocationRoundTripOnTestPeerPhoto() throws {
      let app = launch()
      let first = app.buttons.matching(identifier: "importedPhoto").firstMatch
      try XCTSkipUnless(first.waitForExistence(timeout: 6), "Import the local test peer’s JPEGs.")
      first.tap()
      let add = app.buttons["Add location"]
      try XCTSkipUnless(add.waitForExistence(timeout: 7), "Requires an untagged, writable asset.")
      capture("Original")
      app.buttons["Info"].tap()
      let peer = app.staticTexts.matching(
        NSPredicate(format: "label CONTAINS %@", "FUJIFILM-X70-TEST")
      ).firstMatch
      try XCTSkipUnless(
        peer.waitForExistence(timeout: 4), "Only change a simulator test peer photo.")
      app.buttons["Info"].tap()
      add.tap()
      let save = app.buttons["Save"]
      XCTAssertTrue(save.waitForExistence(timeout: 6))
      XCTAssertFalse(save.isEnabled)
      let start = app.coordinate(withNormalizedOffset: CGVector(dx: 0.45, dy: 0.62))
      start.press(forDuration: 0.2, thenDragTo: start.withOffset(CGVector(dx: 80, dy: -50)))
      XCTAssertTrue(save.wait(for: \.isEnabled, toEqual: true, timeout: 6))
      save.tap()
      // The adapter reads the updated asset back from Photos before Crux offers Adjust.
      let adjust = app.buttons["Adjust location"]
      XCTAssertTrue(adjust.waitForExistence(timeout: 8))
      adjust.tap()
      let remove = app.buttons["Remove location"]
      XCTAssertTrue(remove.waitForExistence(timeout: 6))
      capture("Adjusted")
      remove.tap()
      XCTAssertTrue(add.waitForExistence(timeout: 8))
    }
  #endif

  func testImmersivePaging() throws {
    let app = launch()
    let photos = app.buttons.matching(identifier: "importedPhoto")
    try XCTSkipUnless(
      photos.element(boundBy: 1).waitForExistence(timeout: 5),
      "Import two photos with the local camera peer.")
    photos.firstMatch.tap()
    let position = app.staticTexts["photoPosition"]
    XCTAssertTrue(position.waitForExistence(timeout: 4))
    let center = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    center.tap()
    XCTAssertTrue(position.waitForNonExistence(timeout: 4))
    XCTAssertFalse(app.buttons["Info"].exists)
    app.swipeLeft()
    XCTAssertFalse(position.exists)
    capture("Immersive")
    center.tap()
    XCTAssertTrue(position.waitForExistence(timeout: 4))
    XCTAssertTrue(position.label.hasPrefix("2 of "))
    app.buttons["Info"].tap()
    XCTAssertTrue(
      app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Geotag at import"))
        .firstMatch.waitForExistence(timeout: 4))
    capture("Information")
  }

  private func capture(_ name: String) {
    let image = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    image.name = name
    image.lifetime = .keepAlways
    add(image)
  }

  func testLandscapeInspectorKeepsSelection() throws {
    let app = launch()
    let first = app.buttons.matching(identifier: "importedPhoto").firstMatch
    try XCTSkipUnless(
      first.waitForExistence(timeout: 7), "Import a JPEG with the local camera peer.")
    first.tap()
    let image = app.descendants(matching: .any)["viewerImage"].firstMatch
    XCTAssertTrue(image.waitForExistence(timeout: 5))
    let filename = image.label
    app.buttons["Info"].tap()
    let inspector = app.descendants(matching: .any)["photoInspector"].firstMatch
    XCTAssertTrue(inspector.waitForExistence(timeout: 5))
    let device = XCUIDevice.shared
    defer { device.orientation = .portrait }
    device.orientation = .landscapeLeft
    let alongside = NSPredicate { _, _ in
      app.frame.width > app.frame.height && inspector.frame.width > 0 && image.frame.width > 0
        && image.frame.maxX <= inspector.frame.minX + 1
    }
    let ready = XCTNSPredicateExpectation(predicate: alongside, object: nil)
    XCTAssertEqual(XCTWaiter.wait(for: [ready], timeout: 8), .completed)
    XCTAssertEqual(image.label, filename)
    capture("LandscapeInspector")
    app.buttons["Info"].tap()
    XCTAssertTrue(inspector.waitForNonExistence(timeout: 5))
    XCTAssertEqual(image.label, filename)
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
    XCTAssertTrue(
      app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Geotag at import"))
        .firstMatch.waitForExistence(timeout: 3))
    app.navigationBars.buttons.element(boundBy: 0).tap()
    XCTAssertTrue(photos.firstMatch.waitForExistence(timeout: 3))
  }
}
