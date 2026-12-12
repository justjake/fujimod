import Foundation

struct Status: Decodable {
  enum Phase: String, Decodable {
    case idle, registering, registered, listening, connecting, browsing, importing, complete, failed
  }
  var phase: Phase = .idle
  var camera = ""
  var saved: UInt32 = 0
  var total: UInt32 = 0
  var fraction = 0.0
  var error = ""
  var choose = false
  var gallery: Gallery?
  struct Gallery: Decodable {
    struct Item: Decodable, Identifiable {
      let handle: UInt32
      let id: String
      let photo: Capture
      let saved: Bool
      let preview: Bool
    }
    let count: Int
    let page: Int
    let pages: Int
    let items: [Item]
    let selected: [String: Capture]
    let loading: Bool
  }
}

struct GalleryAction: Codable {
  let action: String
  var handle: UInt32?
  var enabled: Bool?
}

struct Destination: Decodable, Identifiable {
  let id: String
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
  let info: Bool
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
  let tab: String
  let settings: [SettingsSection]
  let camera: String?
  let illustration: String
  let destination: String
  let status: String
  let primary: Control
  let progress: Double?
  let geotag: Control
  let issue: String?
  let hint: String?
  let activity: Bool
  let log: [String]
  let sources: [Control]
  let imported: Bool
  let waiting: String
  let offer: Control?
  let galleryControls: [Control]
  let page: String
  let history: [Receipt]
  let detail: Detail?
  let slots: [String]
}

struct Input: Encodable {
  let event: String
  var action: String?
  var tab: String?
  var id: String?
  var handle: UInt32?
  var name: String?
  var hotspot: Bool?
  var camera: String?
  var resume: Bool?
  var run: UInt64?
  var granted: Bool?
  var items: [Receipt]?
  var item: Receipt?
  var message: String?
  var fix: Fix?
  var time: Date?
  var latitude: Double?
  var longitude: Double?
  var available: Bool?
  var editable: Bool?
  var located: Bool?
  var error: String?
}

struct Operation: Decodable {
  enum Kind: String, Decodable {
    case loadHistory, authorizePhotos, receive, stop, preferences, gallery
    case authorizeLocation, track, matched, openUrl, fetch, setLocation
  }
  let effect: Kind
  let run: UInt64?
  let camera: String?
  let enabled: Bool?
  let resume: Bool?
  let input: GalleryAction?
  let url: URL?
  let fix: Fix?
  let id: String?
  let point: [Double]?
}
struct Frame: Decodable {
  let view: AppView
  let effects: [Operation]
}
