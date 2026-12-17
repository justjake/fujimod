import UIKit
import XCTest
@testable import FujiMod

@MainActor final class CameraNetworkTests: XCTestCase {
  func testHotspotSettingsLinks() async {
    await checkSettingsLinks(.hotspot, [
      "settings-navigation://com.apple.Settings.PersonalHotspot",
      "prefs:root=INTERNET_TETHERING",
      "App-Prefs:root=INTERNET_TETHERING",
    ])
  }

  func testWiFiSettingsLinks() async {
    await checkSettingsLinks(.wifi, [
      "settings-navigation://com.apple.Settings.WiFi",
      "prefs:root=WIFI",
      "App-Prefs:root=WIFI",
    ])
  }

  private func checkSettingsLinks(_ destination: NetworkSettings, _ expected: [String]) async {
    let links = expected + [UIApplication.openSettingsURLString]
    // Include the case where iOS rejects every URL.
    for acceptedIndex in 0...links.count {
      var attempts = [String]()
      await destination.open { url in
        attempts.append(url.absoluteString)
        return attempts.count == acceptedIndex + 1
      }
      XCTAssertEqual(attempts, Array(links.prefix(acceptedIndex + 1)))
    }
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
