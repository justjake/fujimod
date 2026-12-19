import Foundation

// The core owns both deadlines, including the grace period. No interval is
// inferred from photo traffic or from the phone's network route.
struct ContactExpectation: Codable, Equatable {
  let camera: String
  let endpoint: String
  let name: String
  let expectAtMs: Int64
  let alertAtMs: Int64
  let lastContactMs: Int64?

  init?(camera: String, endpoint: String, name: String, expectAtMs: Int64?,
        alertAtMs: Int64?, lastContactMs: Int64?) {
    guard let expectAtMs, let alertAtMs, alertAtMs >= expectAtMs else { return nil }
    self.camera = camera
    self.endpoint = endpoint
    self.name = name
    self.expectAtMs = expectAtMs
    self.alertAtMs = alertAtMs
    self.lastContactMs = lastContactMs
  }

  static let prefix = "contact."
  var identifier: String { Self.prefix + camera }
  // Dismissal follows authenticated contact, even if a projection changes its deadlines.
  var contactToken: String { "\(endpoint):\(lastContactMs.map(String.init) ?? "none")" }
  var token: String { "\(endpoint):\(lastContactMs.map(String.init) ?? "none"):\(expectAtMs):\(alertAtMs)" }
  var alertDate: Date { Date(timeIntervalSince1970: Double(alertAtMs) / 1000) }
  func overdue(at date: Date) -> Bool { date >= alertDate }
  func matches(_ info: [AnyHashable: Any]) -> Bool {
    info["camera"] as? String == camera && info["contact"] as? String == token
  }
}

struct ContactRecoverySnapshot: Codable, Equatable {
  var expectations: [String: ContactExpectation] = [:]
  var dismissed: [String: String] = [:]
  var lastContacts: [String: Int64] = [:]
}
