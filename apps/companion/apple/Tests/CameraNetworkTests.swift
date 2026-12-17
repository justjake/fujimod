import XCTest
@testable import FujiMod

@MainActor final class CameraNetworkTests: XCTestCase {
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
}
