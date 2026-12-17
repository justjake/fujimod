import ActivityKit
import Foundation

struct DeliveryActivity: ActivityAttributes {
  static let cameraURL = URL(string: "fujimod://camera")!
  var camera: String

  enum Phase: String, Codable {
    case listening, connected, importing, paused, waiting, disconnected, complete
  }

  struct ContentState: Codable, Hashable {
    var phase: Phase = .listening
    var completed = 0
    var depth = 0
    var progress = 0.0
    var kilobytesPerSecond: Int?
    var remainingSeconds: Int?
    var lastContact: Date?
    var switchedToWiFi = false

    // ActivityKit advances stale content even while the app is suspended.
    // Silence between shots is normal. Only a pending transfer expects updates.
    var lifetime: TimeInterval? {
      switch phase {
      case .complete, .connected: return 8
      case .importing: return 20
      default: return nil
      }
    }

    func displayPhase(stale: Bool) -> Phase {
      switch phase {
      case .complete, .connected: return stale ? .listening : phase
      case .importing where stale, .waiting: return switchedToWiFi ? .disconnected : .waiting
      default: return phase
      }
    }
  }
}
