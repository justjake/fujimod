import Foundation
import Security
import SwiftUI

// Discovery exposes the destination name. Trust requires a separate, device-bound secret.
// The key never appears in the Crux view, preferences, activity log or launch arguments.
struct TransferPairing {
  let account: String
  private var query: [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: "com.fujimod.companion.transfer",
      kSecAttrAccount as String: account,
      kSecUseDataProtectionKeychain as String: true,
    ]
  }
  private func check(_ status: OSStatus) throws {
    guard status == errSecSuccess else {
      throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
    }
  }

  func key() throws -> [UInt8] {
    var search = query
    search[kSecReturnData as String] = true
    var value: CFTypeRef?
    try check(SecItemCopyMatching(search as CFDictionary, &value))
    guard let data = value as? Data, data.count == 32 else {
      throw CocoaError(.fileReadCorruptFile)
    }
    return Array(data)
  }

  // Namespace receipts by this trust relationship without exposing the secret.
  func identity() throws -> String {
    var scope = [UInt8](repeating: 0, count: 32)
    guard fm_pairing_identity(try key(), &scope) else { throw CocoaError(.fileReadCorruptFile) }
    return String(decoding: scope, as: UTF8.self)
  }

  func randomKey() throws -> [UInt8] {
    var bytes = [UInt8](repeating: 0, count: 32)
    try check(SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes))
    return bytes
  }

  func store(_ bytes: [UInt8]) throws {
    guard bytes.count == 32, bytes.contains(where: { $0 != 0 }) else {
      throw CocoaError(.fileReadCorruptFile)
    }
    var item = query
    item[kSecValueData as String] = Data(bytes)
    item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
    try check(SecItemAdd(item as CFDictionary, nil))
  }

  func forget() throws {
    let status = SecItemDelete(query as CFDictionary)
    if status != errSecItemNotFound { try check(status) }
  }

  func exists() throws -> Bool {
    let result = SecItemCopyMatching(query as CFDictionary, nil)
    if result == errSecItemNotFound { return false }
    try check(result)
    return true
  }

  #if DEBUG && targetEnvironment(simulator)
    // Give the local camera peer the same 36-byte input as a hotspot camera.
    // Keep the handoff inside the simulator sandbox and out of backups.
    func prepareTestPeer(in folder: URL) throws {
      try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
      do { try store(randomKey()) } catch let error as NSError
        where error.domain == NSOSStatusErrorDomain && error.code == Int(errSecDuplicateItem)
      {}
      let file = folder.appending(path: "RECEIVE.BIN")
      let data = try Data(key() + [0, 0, 0, 0])
      try data.write(to: file, options: [.atomic, .completeFileProtection])
    }
  #endif
}

// The phone's hotspot is independent of any camera's transfer key. Store both
// fields together so a changed network can never inherit the previous password.
struct PersonalHotspot {
  private struct Credentials: Codable {
    let name: String
    let password: String
  }

  var account = "personal-hotspot"
  private var query: [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: "com.fujimod.companion.hotspot",
      kSecAttrAccount as String: account,
      kSecUseDataProtectionKeychain as String: true,
    ]
  }

  func load() -> (name: String, password: String)? {
    var search = query
    search[kSecReturnData as String] = true
    var value: CFTypeRef?
    guard SecItemCopyMatching(search as CFDictionary, &value) == errSecSuccess,
      let data = value as? Data,
      let saved = try? JSONDecoder().decode(Credentials.self, from: data)
    else { return nil }
    return (saved.name, saved.password)
  }

  func save(name: String, password: String) {
    guard let data = try? JSONEncoder().encode(Credentials(name: name, password: password))
    else { return }
    let attributes: [String: Any] = [
      kSecValueData as String: data,
      kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
    ]
    let item = query.merging(attributes) { _, new in new }
    if SecItemAdd(item as CFDictionary, nil) == errSecDuplicateItem {
      SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
    }
  }

  func forget() {
    SecItemDelete(query as CFDictionary)
  }
}

// Credentials and QR pixels stay native. Crux owns the pairing steps.
@MainActor final class PairingEntry: ObservableObject {
  @Published var name = ""
  @Published var password = ""
  @Published private(set) var image: CGImage?
  private var key = [UInt8]()

  private let hotspot: PersonalHotspot

  init(hotspot: PersonalHotspot = PersonalHotspot()) {
    self.hotspot = hotspot
  }

  func restoreHotspot() {
    guard image == nil, name.isEmpty, password.isEmpty, let saved = hotspot.load() else { return }
    name = saved.name
    password = saved.password
  }

  func render(for pair: TransferPairing, reuse: Bool = false) -> Int32 {
    guard let bytes = try? (reuse ? pair.key() : pair.randomKey()) else { return -3 }
    var pixels = [UInt8](repeating: 255, count: 128 * 128)
    let capacity = pixels.count
    let side = fm_pairing_qr(
      Array(name.utf8), name.utf8.count, Array(password.utf8),
      password.utf8.count, bytes, &pixels, capacity)
    guard side > 0 else { return side }
    let width = Int(side)
    guard let provider = CGDataProvider(data: Data(pixels.prefix(width * width)) as CFData),
      let symbol = CGImage(
        width: width, height: width, bitsPerComponent: 8, bitsPerPixel: 8,
        bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: [],
        provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
    else { return -3 }
    hotspot.save(name: name, password: password)
    key = bytes
    image = symbol
    password = ""
    return 0
  }

  func save(in pair: TransferPairing) throws { try pair.store(key) }

  func clear() {
    image = nil
    key.removeAll()
    name = ""
    password = ""
  }
}

// Keep the lookup ID and auto-receive preference in the same storage class as
// the pairing. Losing the application container must not strand a saved key.
struct PairingAnchor {
  struct State: Codable, Equatable {
    let guid: UUID
    let receive: Bool
  }
  var account = "receiver"
  var prefix = "hotspot-"
  private var query: [String: Any] {
    [kSecClass as String: kSecClassGenericPassword,
     kSecAttrService as String: "com.fujimod.companion.identity",
     kSecAttrAccount as String: account, kSecUseDataProtectionKeychain as String: true]
  }
  func save(_ state: State) throws {
    let payload = try JSONEncoder().encode(state)
    let attrs: [String: Any] = [kSecValueData as String: payload,
      kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
    var code = SecItemAdd(query.merging(attrs) { _, new in new } as CFDictionary, nil)
    if code == errSecDuplicateItem {
      code = SecItemUpdate(query as CFDictionary, attrs as CFDictionary)
    }
    guard code == errSecSuccess else { throw NSError(domain: NSOSStatusErrorDomain, code: Int(code)) }
  }
  private func saved() throws -> State? {
    var search = query
    search[kSecReturnData as String] = true
    var item: CFTypeRef?
    let code = SecItemCopyMatching(search as CFDictionary, &item)
    if code == errSecItemNotFound { return nil }
    guard code == errSecSuccess else { throw NSError(domain: NSOSStatusErrorDomain, code: Int(code)) }
    guard let data = item as? Data else { throw CocoaError(.fileReadCorruptFile) }
    return try JSONDecoder().decode(State.self, from: data)
  }
  // Older builds named their keys after a random UUID kept only in preferences.
  // Fetch attributes alone. A saved anchor always wins, even after Forget Camera.
  private func mostRecentPairing() throws -> UUID? {
    let search: [String: Any] = [kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: "com.fujimod.companion.transfer",
      kSecUseDataProtectionKeychain as String: true, kSecReturnAttributes as String: true,
      kSecMatchLimit as String: kSecMatchLimitAll]
    var result: CFTypeRef?
    let code = SecItemCopyMatching(search as CFDictionary, &result)
    if code == errSecItemNotFound { return nil }
    guard code == errSecSuccess else { throw NSError(domain: NSOSStatusErrorDomain, code: Int(code)) }
    let items = result as? [[String: Any]] ?? []
    let found = items.compactMap { item -> (Date, UUID)? in
      guard let name = item[kSecAttrAccount as String] as? String, name.hasPrefix(prefix),
            let id = UUID(uuidString: String(name.dropFirst(prefix.count))),
            let date = item[kSecAttrCreationDate as String] as? Date else { return nil }
      return (date, id)
    }.sorted { $0.0 > $1.0 }
    if found.count > 1 && found[0].0 == found[1].0 { return nil }
    return found.first?.1
  }
  func resolve(local: UUID?, receive: Bool?) throws -> State {
    if let state = try saved() { return state }
    let active: UUID?
    if let local, try TransferPairing(account: prefix + local.uuidString).exists() {
      active = local
    } else if receive == nil {
      active = try mostRecentPairing()
    } else {
      active = nil
    }
    let state = State(guid: active ?? local ?? UUID(), receive: receive ?? (active != nil))
    try save(state)
    return state
  }
}
