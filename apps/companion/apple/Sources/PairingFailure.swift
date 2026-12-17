import Foundation

enum PairingFailure: String {
  case phoneRejected, cameraRejected

  var message: String {
    switch self {
    case .phoneRejected: return "The camera rejected this iPhone’s pairing."
    case .cameraRejected: return "This iPhone couldn’t verify the camera."
    }
  }
}
