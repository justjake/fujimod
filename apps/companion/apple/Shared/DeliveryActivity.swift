import ActivityKit
import Foundation

struct DeliveryActivity: ActivityAttributes {
  static let cameraURL = URL(string: "fujimod://camera")!
  static let hotspotURL = URL(string: "fujimod://personal-hotspot")!
  var camera: String
  var illustration: String?

  enum Phase: String, Codable {
    case listening, connected, importing, paused, waiting, disconnected, complete

    var tapURL: URL {
      self == .disconnected ? DeliveryActivity.hotspotURL : DeliveryActivity.cameraURL
    }
  }

  struct ContentState: Codable, Hashable {
    var phase: Phase = .listening
    var filename: String?
    var completed = 0
    var depth = 0
    var progress = 0.0
    var kilobytesPerSecond: Int?
    var remainingSeconds: Int?
    var lastContact: Date?
    var stalePhase: Phase = .listening

    // ActivityKit can advance to the projected stale state while the app is suspended.
    func displayPhase(stale: Bool) -> Phase { stale ? stalePhase : phase }
  }
}
