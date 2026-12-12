import Combine
import CoreLocation
import Foundation

struct Fix: Codable {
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

// Only in memory for this outing. Never assign the import location to an old photograph.
final class Track: @unchecked Sendable {
  private let lock = NSLock()
  private var samples = [Fix]()

  func append(_ fix: Fix) {
    guard fix.accuracy >= 0, fix.accuracy <= 5000 else { return }
    lock.withLock {
      if let last = samples.last, fix.time.timeIntervalSince(last.time) < 5 { return }
      samples.append(fix)
      if samples.count > 18000 { samples.removeFirst(1000) }
    }
  }
  func closest(to date: Date) -> CLLocation? {
    lock.withLock {
      guard
        let match = samples.min(by: {
          abs($0.time.timeIntervalSince(date)) < abs($1.time.timeIntervalSince(date))
        }),
        abs(match.time.timeIntervalSince(date)) <= 300
      else { return nil }
      return match.location
    }
  }
  func erase() { lock.withLock { samples.removeAll() } }
}

final class Geotags: NSObject, CLLocationManagerDelegate, ObservableObject {
  private let manager = CLLocationManager()
  let track = Track()
  @Published private(set) var wanted = false
  @Published private(set) var active = false
  @Published private(set) var issue: String?
  @Published private(set) var lastUpdate: Date?
  var record: (String) -> Void = { _ in }

  override init() {
    super.init()
    manager.delegate = self
    manager.desiredAccuracy = kCLLocationAccuracyHundredMeters
    manager.distanceFilter = kCLDistanceFilterNone
    manager.pausesLocationUpdatesAutomatically = false
  }

  func set(_ on: Bool) {
    wanted = on
    issue = nil
    if !on {
      manager.stopUpdatingLocation()
      manager.allowsBackgroundLocationUpdates = false
      active = false
      lastUpdate = nil
      track.erase()
      record("Geotagging stopped")
    } else if manager.authorizationStatus == .notDetermined {
      manager.requestWhenInUseAuthorization()
    } else {
      update()
    }
  }
  func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
    if wanted { update() }
  }
  private func update() {
    switch manager.authorizationStatus {
    case .authorizedAlways, .authorizedWhenInUse:
      guard !active else { return }
      manager.allowsBackgroundLocationUpdates = true
      manager.showsBackgroundLocationIndicator = true
      manager.startUpdatingLocation()
      active = true
      record(
        manager.accuracyAuthorization == .reducedAccuracy
          ? "Approximate location started" : "Location started")
    case .denied, .restricted:
      set(false)
      issue = "Location access is off in Settings."
    default: break
    }
  }
  func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
    guard active else { return }
    for location in locations
    where location.horizontalAccuracy >= 0 && location.horizontalAccuracy <= 5000 {
      track.append(Fix(location))
      if lastUpdate == nil || location.timestamp.timeIntervalSince(lastUpdate!) >= 60 {
        lastUpdate = location.timestamp
        record("Location update")
      }
      issue = nil
    }
  }
  func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
    if active { issue = error.localizedDescription }
  }
}
