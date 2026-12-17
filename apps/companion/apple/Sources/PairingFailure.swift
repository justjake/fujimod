import Foundation

// The camera reports its previous failure before this connection authenticates.
// Wait for the matching attempt to fail too. A successful retry must never flash
// a warning, and an unverified report alone must never change the pairing.
enum PairingFailure: String {
  case phoneRejected, cameraRejected

  var message: String {
    switch self {
    case .phoneRejected: return "The camera rejected this iPhone’s pairing."
    case .cameraRejected: return "This iPhone couldn’t verify the camera."
    }
  }
}

struct PairingMonitor {
  private var reported: (session: Int, connection: Int)?
  private(set) var failure: PairingFailure?

  init(failure: PairingFailure? = nil) { self.failure = failure }

  mutating func observe(_ row: ConnectionEvent) {
    switch row.event {
    case "Connect.forgotten", "Connect.paired":
      failure = nil
      reported = nil
    case "receiver.Accepted":
      reported = nil
    case "camera.Report" where row.fields["lastFailure"] == 8:
      reported = (row.session, row.connection)
    case "receiver.ReadOffer" where row.failure:
      if let reported, reported.session == row.session, reported.connection == row.connection {
        failure = .phoneRejected
      }
      reported = nil
    case "receiver.VerifyOffer" where row.cause == 9:
      failure = .cameraRejected
      reported = nil
    case "receiver.VerifyOffer" where row.cause == 0,
         "receiver.Authenticated" where row.cause == 0:
      failure = nil
      reported = nil
    default: break
    }
  }
}
