// Run with the production pairing reducer and ConnectionEvent definition from ConnectionLog.swift.
import Foundation
@main struct TestPairingAlerts {
  static func main() {
    var monitor = PairingMonitor()
    func observe(_ event: String, _ detail: Int = 0, session: Int = 1, connection: Int = 1, report: Int = 0) {
      monitor.observe(ConnectionEvent(id: UUID(), date: Date(), session: session, event: event,
        fields: ["detail": detail, "connection": connection, "lastFailure": report]))
    }
    for error in [0, 1, 2, 6, 7, 9, 12] {
      observe("camera.Report", report: error)
      observe("receiver.ReadOffer", 2)
      precondition(monitor.failure == nil)
    }
    observe("camera.Report", report: 8)
    precondition(monitor.failure == nil)
    observe("receiver.ReadOffer", 3, session: 2)
    precondition(monitor.failure == nil)
    observe("camera.Report", report: 8)
    observe("receiver.ReadOffer", 3, connection: 2)
    precondition(monitor.failure == nil)
    observe("camera.Report", report: 8)
    observe("receiver.VerifyOffer")
    observe("receiver.ReadTransfer", 2)
    precondition(monitor.failure == nil)
    observe("camera.Report", report: 8)
    observe("receiver.ReadOffer", 3)
    precondition(monitor.failure == .phoneRejected)
    observe("receiver.Accepted")
    observe("camera.Report", report: 2)
    observe("receiver.ReadOffer", 2)
    precondition(monitor.failure == .phoneRejected)
    observe("receiver.Authenticated")
    precondition(monitor.failure == nil)
    for event in ["Connect.forgotten", "Connect.paired", "receiver.VerifyOffer"] {
      observe("receiver.VerifyOffer", 9)
      precondition(monitor.failure == .cameraRejected)
      observe(event)
      precondition(monitor.failure == nil)
    }
    print("Pairing alert transitions passed")
  }
}
