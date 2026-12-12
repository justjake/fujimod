import Combine
import CoreLocation
import Foundation

struct Fix: Codable, Equatable {
  let time: Date
  let latitude: Double
  let longitude: Double
  let accuracy: Double

  init(_ location: CLLocation) {
    time = location.timestamp
    latitude = location.coordinate.latitude
    longitude = location.coordinate.longitude
    accuracy = location.horizontalAccuracy
  }

  var location: CLLocation {
    CLLocation(
      coordinate: CLLocationCoordinate2D(latitude: latitude, longitude: longitude),
      altitude: 0, horizontalAccuracy: accuracy, verticalAccuracy: -1, timestamp: time)
  }
}

final class LocationAdapter: NSObject, CLLocationManagerDelegate {
  private let manager = CLLocationManager()
  var send: ((Input) -> Void)?
  override init() {
    super.init()
    manager.delegate = self
    manager.desiredAccuracy = kCLLocationAccuracyHundredMeters
    manager.distanceFilter = kCLDistanceFilterNone
    #if os(iOS)
      manager.pausesLocationUpdatesAutomatically = false
    #endif
  }
  func request() {
    if manager.authorizationStatus == .notDetermined {
      #if os(macOS)
        manager.requestAlwaysAuthorization()
      #else
        manager.requestWhenInUseAuthorization()
      #endif
    } else {
      locationManagerDidChangeAuthorization(manager)
    }
  }
  func track(_ enabled: Bool) {
    #if os(iOS)
      manager.allowsBackgroundLocationUpdates = enabled
      manager.showsBackgroundLocationIndicator = enabled
    #endif
    if enabled { manager.startUpdatingLocation() } else { manager.stopUpdatingLocation() }
  }
  func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
    switch manager.authorizationStatus {
    case .notDetermined: return
    case .denied, .restricted: send?(.locationPermission(granted: false))
    default: send?(.locationPermission(granted: true))
    }
  }
  func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
    for sample in locations { send?(.location(fix: Fix(sample))) }
  }
  func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
    send?(.locationError(message: error.localizedDescription))
  }
}
