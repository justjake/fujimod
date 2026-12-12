import CryptoKit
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
    let scope = Data("FujiMod receipt scope".utf8) + Data(try key())
    return SHA256.hash(data: scope).prefix(16).map { String(format: "%02x", $0) }.joined()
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

// Ephemeral secure inputs and pixels stay native. Crux owns the pairing steps.
@MainActor final class PairingEntry: ObservableObject {
  @Published var name = ""
  @Published var password = ""
  @Published private(set) var image: CGImage?
  private var key = [UInt8]()

  func render(for pair: TransferPairing) -> Int32 {
    guard let bytes = try? pair.randomKey() else { return -3 }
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

struct PairCamera: View {
  @EnvironmentObject private var session: Session
  @Environment(\.displayScale) private var scale
  @Environment(\.scenePhase) private var phase
  @ObservedObject var entry: PairingEntry
  let form: AppView.Pairing
  @FocusState private var focus: Field?
  private enum Field { case name, password }

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 22) {
        if form.code {
          if let symbol = entry.image {
            GeometryReader { proxy in
              let modules = CGFloat(symbol.width)
              // Keep the entire square, including all four white modules, inside the corner arcs.
              let size = floor(max(0, proxy.size.width - 10) * scale / modules) * modules / scale
              ZStack {
                Color.white
                if phase == .active {
                  Image(decorative: symbol, scale: 1).interpolation(.none).resizable()
                    .frame(width: size, height: size)
                }
              }.clipShape(.rect(cornerRadius: 14))
            }.aspectRatio(1, contentMode: .fit).privacySensitive()
              .accessibilityElement().accessibilityLabel(form.title).accessibilityIdentifier(
                "pairQR")
          }
          Label(entry.name, systemImage: "personalhotspot").font(.headline).privacySensitive()
          Text(form.instruction).foregroundStyle(.secondary)
        } else {
          Text(form.instruction).foregroundStyle(.secondary)
          VStack(spacing: 0) {
            HStack(spacing: 14) {
              Image(systemName: "personalhotspot").frame(width: 24).accessibilityHidden(true)
              TextField(form.name, text: $entry.name)
                .focused($focus, equals: .name).submitLabel(.next)
                .onSubmit { focus = .password }.padding(.vertical, 17)
                .accessibilityIdentifier("networkName")
            }
            Divider().padding(.leading, 38)
            HStack(spacing: 14) {
              Image(systemName: "key").frame(width: 24).accessibilityHidden(true)
              SecureField(form.password, text: $entry.password)
                .focused($focus, equals: .password).submitLabel(.done)
                .onSubmit { submit() }.padding(.vertical, 17)
                .accessibilityIdentifier("networkPassword")
            }
          }.padding(.horizontal, 18).panel().autocorrectionDisabled()
            #if os(iOS)
              .textInputAutocapitalization(.never)
            #endif
        }
        if let issue = session.view.issue { Text(issue).foregroundStyle(.orange).font(.footnote) }
        Button(action: submit) {
          Label(form.submit.title, systemImage: symbol(form.submit.icon))
            .font(.headline).frame(maxWidth: .infinity).padding(.vertical, 8)
        }.buttonStyle(.borderedProminent).buttonBorderShape(.capsule).tint(.white)
          .foregroundStyle(.black).disabled(!form.submit.enabled)
      }.frame(maxWidth: 520).padding(20).frame(maxWidth: .infinity)
    }.background(.black).navigationTitle(form.title)
  }

  private func submit() {
    focus = nil
    session.invoke(form.submit.action)
  }
}
