import UIKit
import XCTest
@testable import FujiMod

@MainActor final class CameraNetworkTests: XCTestCase {
  private func callback(_ url: URL, name: String) throws -> URL {
    let parts = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
    XCTAssertEqual(parts.scheme, "shortcuts")
    XCTAssertEqual(parts.host, "x-callback-url")
    XCTAssertEqual(parts.path, "/run-shortcut")
    let items = try XCTUnwrap(parts.queryItems)
    XCTAssertEqual(items.map(\.name), ["name", "x-error"])
    XCTAssertEqual(items.first?.value, name)
    let error = try XCTUnwrap(items.last?.value)
    return try XCTUnwrap(URL(string: error + "?errorDomain=NSCocoaErrorDomain&errorCode=4"))
  }

  func testSignedHotspotAutomation() throws {
    let file = try ShortcutFile.hotspotAutomation()
    XCTAssertEqual(file.lastPathComponent, "FugakuLink Enable Hotspot.shortcut")
    XCTAssertTrue(try Data(contentsOf: file).starts(with: "AEA1".utf8))
  }

  func testSettingsShortcuts() async throws {
    let suite = UUID().uuidString
    let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    for (pane, name) in [
      (NetworkSettings.wifi, "FugakuLink Wi-Fi Settings"),
      (.hotspot, "FugakuLink Personal Hotspot Settings"),
      (.recovery, "Fujimod Hotspot Recovery"),
    ] {
      var opened = [URL]()
      let shortcuts = SettingsShortcuts(defaults: defaults) { opened.append($0); return true }
      await shortcuts.request(pane)
      XCTAssertEqual(shortcuts.prompt, .init(pane: pane, kind: .setup))
      XCTAssertTrue(opened.isEmpty)
      shortcuts.prompt = nil
      await shortcuts.add(pane)
      let file = try XCTUnwrap(opened.first)
      XCTAssertTrue(file.isFileURL)
      XCTAssertEqual(file.lastPathComponent, name + ".shortcut")
      XCTAssertTrue(try Data(contentsOf: file).starts(with: "AEA1".utf8))

      // A canceled import must leave Add available.
      await shortcuts.request(pane)
      XCTAssertEqual(shortcuts.prompt, .init(pane: pane, kind: .setup))
      await shortcuts.run(pane)
      let first = try callback(XCTUnwrap(opened.last), name: name)
      let nextLaunch = SettingsShortcuts(defaults: defaults) { opened.append($0); return true }
      await nextLaunch.request(pane)
      XCTAssertNil(nextLaunch.prompt)
      XCTAssertEqual(opened.count, 3)
      let latest = try callback(XCTUnwrap(opened.last), name: name)
      nextLaunch.handleError(first)
      XCTAssertNil(nextLaunch.prompt)

      let relaunched = SettingsShortcuts(defaults: defaults) { _ in false }
      relaunched.handleError(latest)
      XCTAssertEqual(relaunched.prompt, .init(pane: pane, kind: .failed))
      relaunched.prompt = nil
      relaunched.handleError(latest)
      XCTAssertNil(relaunched.prompt)
      await relaunched.request(pane)
      XCTAssertEqual(relaunched.prompt, .init(pane: pane, kind: .setup))

      await relaunched.run(pane)
      XCTAssertEqual(relaunched.prompt, .init(pane: pane, kind: .unavailable))
      await nextLaunch.request(pane)
      XCTAssertEqual(nextLaunch.prompt, .init(pane: pane, kind: .setup))
    }
  }

  func testShortcutFailureOnlyResetsItsOwnDestination() async throws {
    let suite = UUID().uuidString
    let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    var opened = [URL]()
    let shortcuts = SettingsShortcuts(defaults: defaults) { opened.append($0); return true }
    await shortcuts.run(.recovery)
    await shortcuts.run(.hotspot)
    let error = try callback(XCTUnwrap(opened.first), name: NetworkSettings.recovery.name)
    shortcuts.handleError(error)
    XCTAssertEqual(shortcuts.prompt, .init(pane: .recovery, kind: .failed))
    shortcuts.prompt = nil
    await shortcuts.request(.hotspot)
    XCTAssertNil(shortcuts.prompt)
    XCTAssertEqual(opened.count, 3)
    await shortcuts.request(.recovery)
    XCTAssertEqual(shortcuts.prompt, .init(pane: .recovery, kind: .setup))
  }

  func testNetworkTypeRequiresEvidence() {
    let home = PhoneWiFi(address: "192.168.0.3", connected: true)
    XCTAssertEqual(home.label(verified: false), "Wi-Fi Network")
    XCTAssertEqual(home.label(verified: true), "Camera Hotspot")
    XCTAssertEqual(PhoneWiFi().label(verified: true), "Not Connected")
    let hosted = PhoneWiFi(address: "172.20.10.1", connected: true, hosting: true)
    XCTAssertEqual(hosted.label(verified: true), "Personal Hotspot")
  }

  func testRemoteCheckCannotUseCellularOrHotspotOrAnUnrelatedRoute() async {
    let network = CameraNetwork()
    for wifi in [PhoneWiFi(), PhoneWiFi(address: "172.20.10.1", connected: true, hosting: true),
                 PhoneWiFi(address: "127.0.0.1", connected: true)] {
      network.update(wifi)
      XCTAssertNil(network.issue)
      let result = await network.check()
      XCTAssertNil(result)
      XCTAssertFalse(network.verified)
      XCTAssertFalse(network.checking)
      XCTAssertNotNil(network.issue)
    }
  }

  func testStockX70ClockDerivedLeases() {
    for octet in 0...255 {
      let phone = PhoneWiFi(address: "192.168.\(octet).2", connected: true, netmask: 0xffff0000)
      XCTAssertTrue(phone.cameraCandidate)
    }
  }

  func testAutomaticDiscoveryRetriesQuietlyUntilVerified() async {
    let now = ContinuousClock.now
    var attempts: [UInt32] = []
    let network = CameraNetwork { local in
      attempts.append(local)
      return attempts.count == 1 ? (false, "Timed out") : (true, "FUJIFILM-X70")
    }
    let wifi = PhoneWiFi(address: "192.168.115.2", connected: true, netmask: 0xffff0000)
    network.update(wifi)
    await network.discover(available: false, now: now)
    XCTAssertTrue(attempts.isEmpty)
    await network.discover(available: true, now: now)
    XCTAssertNil(network.issue)
    XCTAssertFalse(network.verified)
    network.update(wifi)
    await network.discover(available: true, now: now + .seconds(59))
    XCTAssertEqual(attempts, [0xc0a87302])
    await network.discover(available: true, now: now + .seconds(60))
    XCTAssertEqual(network.detected, "FUJIFILM-X70")
    XCTAssertNotNil(network.detectedAt)
    await network.discover(available: true, now: now + .seconds(180))
    network.forget()
    await network.discover(available: true, now: now + .seconds(240))
    XCTAssertFalse(network.verified)
    XCTAssertEqual(attempts.count, 2)
    network.update(PhoneWiFi())
    network.update(wifi)
    await network.discover(available: true, now: now + .seconds(241))
    XCTAssertEqual(attempts.count, 3)
  }

  func testManualCheckCanRetryImmediatelyAndKeepsItsErrorVisible() async {
    var attempts = 0
    let network = CameraNetwork { _ in
      attempts += 1
      return attempts == 3 ? (true, "X70") : (false, "Timed out")
    }
    network.update(PhoneWiFi(address: "192.168.115.2", connected: true, netmask: 0xffff0000))
    await network.discover(available: true)
    XCTAssertNil(network.issue)
    _ = await network.check()
    XCTAssertEqual(network.issue, "Timed out")
    let name = await network.check()
    XCTAssertEqual(name, "X70")
    XCTAssertNil(network.issue)
  }

  func testDiscoverySkipsOtherNetworksAndDropsStaleResults() async {
    var attempts = 0
    var changeRoute: (() -> Void)?
    let network = CameraNetwork { _ in
      attempts += 1
      changeRoute?()
      return (true, "X70")
    }
    for wifi in [PhoneWiFi(), PhoneWiFi(address: "192.168.0.2", connected: false),
                 PhoneWiFi(address: "192.168.0.2", connected: true, hosting: true),
                 PhoneWiFi(address: "192.168.0.1", connected: true),
                 PhoneWiFi(address: "192.168.115.2", connected: true, netmask: 0xffffff00)] {
      network.update(wifi)
      await network.discover(available: true)
    }
    XCTAssertEqual(attempts, 0)
    changeRoute = { [weak network] in network?.update(PhoneWiFi()) }
    network.update(PhoneWiFi(address: "192.168.0.2", connected: true, netmask: 0xffffff00))
    await network.discover(available: true)
    XCTAssertEqual(attempts, 1)
    XCTAssertFalse(network.verified)
    XCTAssertNil(network.issue)
  }
}
