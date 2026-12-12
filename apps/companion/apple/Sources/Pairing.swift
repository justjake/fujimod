import Foundation
import Security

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

  func create() throws {
    var bytes = [UInt8](repeating: 0, count: 32)
    try check(SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes))
    var item = query
    item[kSecValueData as String] = Data(bytes)
    item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
    try check(SecItemAdd(item as CFDictionary, nil))
  }

  func forget() throws {
    let status = SecItemDelete(query as CFDictionary)
    if status != errSecItemNotFound { try check(status) }
  }

  #if DEBUG && os(iOS)
    func exists() throws -> Bool {
      let result = SecItemCopyMatching(query as CFDictionary, nil)
      if result == errSecItemNotFound { return false }
      try check(result)
      return true
    }

    func provision(_ folder: URL) throws {
      guard folder.startAccessingSecurityScopedResource() else {
        throw CocoaError(.fileWriteNoPermission)
      }
      defer { folder.stopAccessingSecurityScopedResource() }
      let info = try folder.resourceValues(forKeys: [
        .isUbiquitousItemKey, .volumeIsLocalKey, .volumeIsRemovableKey,
      ])
      guard info.isUbiquitousItem != true, info.volumeIsLocal == true,
        info.volumeIsRemovable == true
      else { throw CocoaError(.fileWriteNoPermission) }
      var failure: NSError?
      var result: Result<Void, Error>?
      NSFileCoordinator().coordinate(writingItemAt: folder, options: [], error: &failure) { url in
        result = Result { try writePairing(in: url) }
      }
      if let failure { throw failure }
      guard let result else { throw CocoaError(.fileWriteUnknown) }
      try result.get()
    }

    func writePairing(in folder: URL) throws {
      guard folder.lastPathComponent.uppercased() == "FUJIMOD",
        FileManager.default.fileExists(atPath: folder.appending(path: "NETWORKS.JSN").path)
      else { throw CocoaError(.fileNoSuchFile) }
      try create()
      do {
        let target = folder.appending(path: "RECEIVE.BIN")
        try Data(key() + [0, 0, 0, 0]).write(to: target, options: .withoutOverwriting)
      } catch {
        try forget()
        throw error
      }
    }
  #endif

  #if DEBUG && targetEnvironment(simulator)
    // Give the local camera peer the same 36-byte input as a hotspot camera.
    // Keep the handoff inside the simulator sandbox and out of backups.
    func prepareTestPeer(in folder: URL) throws {
      try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
      do { try create() } catch let error as NSError
        where error.domain == NSOSStatusErrorDomain && error.code == Int(errSecDuplicateItem)
      {}
      let file = folder.appending(path: "RECEIVE.BIN")
      let data = try Data(key() + [0, 0, 0, 0])
      try data.write(to: file, options: [.atomic, .completeFileProtection])
    }
  #endif
}
