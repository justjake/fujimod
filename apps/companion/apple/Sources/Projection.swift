import Foundation

struct Status: Decodable {
  let camera: String
  let gallery: Gallery?
  struct Gallery: Decodable {
    struct Item: Decodable, Identifiable {
      let handle: UInt32
      let id: String
      let photo: Capture
      let saved: Bool
      let selected: Bool
      let enabled: Bool
      let accessibility: String
      let preview: Bool
    }
    let count: Int
    let page: Int
    let pages: Int
    let items: [Item]
    let loading: Bool
  }
}

struct GalleryAction: Codable, Equatable {
  let action: String
  var handle: UInt32?
  var enabled: Bool?
}

enum Screen: String, Codable { case camera, photos, settings, recipes }

struct Destination: Decodable, Identifiable {
  let id: Screen
  let heading: String
  let title: String
  let icon: String
}

struct Control: Decodable, Identifiable {
  let action: String
  let title: String
  let icon: String
  let enabled: Bool
  let checked: Bool?
  var id: String { action }
}

struct SettingsSection: Decodable, Identifiable {
  let value: [String]?
  let title: String
  let controls: [Control]
  var id: String { title }
}

struct Detail: Decodable, Identifiable {
  let id: String
  struct Page: Decodable, Identifiable {
    let id: String
    let offset: Int
  }
  let pages: [Page]
  let info: Control
  let immersive: Bool
  let chrome: Control
  let close: String
  let locationTitle: String
  let exposure: [Reading]
  struct Reading: Decodable {
    let title, value: String
  }
  let metadata: [Metadata]
  struct Metadata: Decodable, Identifiable {
    let title: String
    var id: String { title }
    let value: Value
    enum Value: Decodable {
      case text(value: String)
      case cameraTime(value: String)
      case timestamp(value: Date)
      case bytes(value: UInt32)
    }
  }
  let next: Control
  let previous: Control
  let position: String
  let editing: Bool
  let loading: Bool
  let issue: String?
  let fullSize: Control?
  let edit: Control?
  let remove: Control?
  let save: Control
  let cancel: Control
}

struct AppView: Decodable {
  let receiver: Status
  let destinations: [Destination]
  let tab: Screen
  let settings: [SettingsSection]
  struct Recovery: Decodable, Identifiable {
    let id, title, message: String
    let check: Control?
    let retry: Control
  }
  let recovery: [Recovery]
  let camera: String?
  let illustration: String?
  let destination: String
  let status: String
  struct Pairing: Decodable {
    let title: String
    let code: Bool
    let instruction: String
    let name: String
    let password: String
    let submit: Control
    let cancel: Control
  }
  let setup: Pairing?
  let alternative: Control?
  let primary: Control
  let primaryRow: Bool
  let progress: Double?
  let geotag: Control
  let issue: String?
  let hint: String?
  let activity: Bool
  let log: [String]
  let sources: [Control]
  let activityButton: Control
  let dismiss: String
  let recent: [String]
  let showImports: Control
  let lastImport: String
  let open: String
  let sourceLabel: String
  let noImports: String
  let connection: String
  let recipes: RecipeBrowser?
  let source: String
  let waiting: String
  let offer: Control?
  let galleryControls: GalleryControls?
  struct GalleryControls: Decodable {
    let done: Control
    let toggle: String
    let paging: Paging?
    let download: Control
    struct Paging: Decodable {
      let previous: Control
      let position: String
      let next: Control
    }
  }
  let historyVersion: UInt64
  var receipts: [Receipt]?
  var history: [Receipt] { receipts ?? [] }
  let detail: Detail?
}

// Control IDs are opaque. A new menu item using existing effects needs no shell change.
enum ReadAccess: String, Codable { case undetermined, denied, limited, full }
enum AssetFailure: String, Codable { case missing, denied, unavailable }

enum Input: Codable {
  case recipes(event: RecipeEvent)
  case refresh
  case transferExpired(request: UInt64)
  case launch(
    name: String, hotspot: Bool, suspends: Bool = false, profile: String? = nil,
    camera: String? = nil, resume: Bool)
  case pairingResult(request: UInt64, status: Int32, profile: String? = nil)
  case navigate(tab: Screen)
  case invoke(action: String, id: String? = nil, handle: UInt32? = nil)
  case permission(run: UInt64, granted: Bool)
  case ended(run: UInt64)
  case failure(message: String)
  case history(items: [Receipt])
  case locationPermission(granted: Bool)
  case location(fix: Fix)
  case locationError(message: String)
  case match(time: Date)
  case photoAccess(access: ReadAccess, request: UInt64? = nil)
  case asset(
    request: UInt64, available: Bool, editable: Bool, located: Bool, failure: AssetFailure? = nil,
    error: String? = nil)
  case center(latitude: Double, longitude: Double)
  case activity(message: String)
}

enum Operation: Decodable, Equatable {
  case loadRecipes
  case saveRecipes(request: UInt64, content: String)
  case renderCode(request: UInt64)
  case clearCode
  case savePairing(request: UInt64)
  case forgetPairing(request: UInt64)
  case loadHistory(retry: String?)
  case beginTransfer(request: UInt64)
  case endTransfer(request: UInt64)
  case authorizePhotos(run: UInt64)
  case receive(run: UInt64, live: Bool, camera: String?)
  case stop
  case preferences(camera: String?, resume: Bool)
  case gallery(input: GalleryAction)
  case authorizeLocation
  case track(enabled: Bool)
  case matched(fix: Fix?)
  case openUrl(url: URL)
  case authorizeRead(request: UInt64)
  case fetch(request: UInt64, id: String)
  case cancelFetch
  case setLocation(request: UInt64, id: String, point: [Double]?)
}

struct Frame: Decodable {
  var view: AppView
  let effects: [Operation]
}
