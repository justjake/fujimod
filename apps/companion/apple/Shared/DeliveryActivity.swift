import ActivityKit

struct DeliveryActivity: ActivityAttributes {
  struct ContentState: Codable, Hashable {
    var completed: Int
    var depth: Int
    var progress: Double
    var kilobytesPerSecond: Int?
    var remainingSeconds: Int?
    var interrupted: Bool
  }
  var camera: String
}
