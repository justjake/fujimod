import Combine
import CompanionTypes
import CoreLocation
import Foundation

extension Fix {
  init(_ point: CLLocation) {
    self.init(
      time: point.timestamp.timeIntervalSinceReferenceDate,
      latitude: point.coordinate.latitude, longitude: point.coordinate.longitude,
      accuracy: point.horizontalAccuracy)
  }
  var location: CLLocation {
    CLLocation(
      coordinate: CLLocationCoordinate2D(latitude: latitude, longitude: longitude),
      altitude: 0, horizontalAccuracy: accuracy, verticalAccuracy: -1,
      timestamp: Date(timeIntervalSinceReferenceDate: time))
  }
}

final class LocationAdapter: NSObject, CLLocationManagerDelegate {
  private let manager = CLLocationManager()
  var send: ((Connect) -> Void)?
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
    #if os(iOS)
    Diagnostics.shared.record(
      "locationPermission", ["value": Int(manager.authorizationStatus.rawValue)])
    #endif
    switch manager.authorizationStatus {
    case .notDetermined: return
    case .denied, .restricted: send?(.locationPermission(false))
    default: send?(.locationPermission(true))
    }
  }
  func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
    for sample in locations { send?(.sample(Fix(sample))) }
  }
  func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
    #if os(iOS)
    Diagnostics.shared.record("locationError", ["code": (error as NSError).code])
    #endif
    send?(.failure(error.localizedDescription))
  }
}
