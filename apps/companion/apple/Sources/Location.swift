import Combine
import CompanionTypes
import CoreLocation
import Foundation
import SwiftUI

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
  func track(_ request: Sampling?) {
    #if os(iOS)
      manager.allowsBackgroundLocationUpdates = request?.background == true
      manager.showsBackgroundLocationIndicator = request?.background == true
    #endif
    guard let request else {
      manager.stopUpdatingLocation()
      return
    }
    manager.desiredAccuracy = Double(request.accuracyM)
    manager.distanceFilter = request.distanceM == 0 ? kCLDistanceFilterNone : Double(request.distanceM)
    manager.startUpdatingLocation()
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

struct GeolocationSection: View {
  let geo: GeoScreen
  let send: (Connect) -> Void

  private func choices(_ title: String, _ options: [GeoChoice]) -> some View {
    Picker(
      title,
      selection: Binding(
        get: { options.first(where: { $0.selected })?.title ?? "" },
        set: { name in
          if let option = options.first(where: { $0.title == name }) { send(option.event) }
        })
    ) {
      ForEach(options, id: \.title) { option in Text(option.title).tag(option.title) }
    }.pickerStyle(.menu)
  }

  var body: some View {
    Section {
      choices("Geolocation", geo.modes)
      if !geo.power.isEmpty { choices("Location Accuracy", geo.power) }
      if geo.canPush {
        Button("Send Location to X70") { send(.sendLocation) }.disabled(geo.busy)
      }
      if let status = geo.status { Text(status).foregroundStyle(.secondary) }
    } footer: {
      #if os(iOS)
        if geo.recording {
          Text("Recording your location helps FujiMod keep listening for photos in the background or when your screen is locked.")
        } else {
          Text("Choose Record for Import or Both to help FujiMod keep listening for photos in the background or when your screen is locked.")
        }
      #else
        if geo.recording {
          Text("FujiMod records your location in the background, even when the screen is locked.")
        }
      #endif
    }
  }
}
