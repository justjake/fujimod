import SwiftUI

@_cdecl("fm_pc_progress")
func pcProgress(_ bytes: UInt32, _ size: UInt32, _ elapsed: UInt64) {
  DispatchQueue.main.async {
    PCImport.shared.record(Int(bytes), size: Int(size), microseconds: Int(elapsed))
  }
}

@MainActor final class PCImport: ObservableObject {
  static let shared = PCImport()
  @Published var address = UserDefaults.standard.string(forKey: "PCAddress") ?? "" {
    didSet { UserDefaults.standard.set(address, forKey: "PCAddress") }
  }
  @Published private(set) var learned = UserDefaults.standard.string(forKey: "LastPeer")
  @Published private(set) var bytes = 0
  @Published private(set) var size = 0
  @Published private(set) var speed = 0
  private var lastSample = 0
  private var lastReport = 0
  var suggested: String { learned ?? "172.20.10.2" }
  var target: String {
    let entered = address.trimmingCharacters(in: .whitespacesAndNewlines)
    return entered.isEmpty ? suggested : entered
  }

  func learn(_ ip: UInt32) {
    let value = [24,16,8,0].map { String((ip >> $0) & 255) }.joined(separator: ".")
    guard value != learned else { return }
    learned = value
    UserDefaults.standard.set(value, forKey: "LastPeer")
  }
  func begin(register: Bool) {
    bytes = 0
    size = 0
    speed = 0
    lastSample = 0
    Diagnostics.shared.record("pc.listen", ["registering": register ? 1 : 0])
  }
  func status(_ phase: String) -> String {
    switch phase {
    case "Registering": return "Waiting for camera registration"
    case "Listening": return "Ready for playback import"
    case "Idle" where bytes > 0 && bytes == size: return "Last transfer"
    default: return phase
    }
  }
  func record(_ current: Int, size total: Int, microseconds: Int) {
    if current == 0 { lastSample = 0; lastReport = 0 }
    guard current == 0 || current == total || microseconds - lastSample >= 250_000 else { return }
    lastSample = microseconds
    size = total
    bytes = current
    speed = microseconds == 0 ? 0 : current * 1000 / microseconds
    if current == 0 || current == total || microseconds - lastReport >= 1_000_000 {
      Diagnostics.shared.record("pc.progress", ["bytes": current, "expected": total, "elapsedUs": microseconds, "speed": speed])
      lastReport = microseconds
    }
  }
}

struct PCImportPanel: View {
  @ObservedObject private var pc = PCImport.shared
  let destination: String
  let editable: Bool
  let progress: Double
  var body: some View {
    LabeledContent("Destination", value: destination)
    LabeledContent("Camera IP") {
      if editable {
        TextField("Camera IP", text: $pc.address, prompt: Text(pc.suggested).foregroundStyle(.secondary))
          .keyboardType(.decimalPad).autocorrectionDisabled()
          .multilineTextAlignment(.trailing).monospacedDigit()
      } else { Text(pc.target).monospacedDigit() }
    }
    if pc.address.isEmpty {
      Label(pc.learned == nil ? "Suggested hotspot address" : "Last paired connection",
            systemImage: pc.learned == nil ? "personalhotspot" : "checkmark.circle")
        .foregroundStyle(.secondary).font(.footnote)
    }
    if pc.size > 0 {
      VStack(spacing: 8) {
        LabeledContent(pc.bytes < pc.size ? "Current photo" : "Last photo") {
          Text("\(pc.speed.formatted()) KB/s").fontWeight(.semibold)
        }
        ProgressView(value: Double(pc.bytes) / Double(pc.size))
        LabeledContent("Received", value: String(format: "%.2f / %.2f MB", Double(pc.bytes)/1e6, Double(pc.size)/1e6))
          .font(.footnote).foregroundStyle(.secondary)
        if progress > 0 && progress < 1 {
          LabeledContent("Batch", value: progress.formatted(.percent))
          ProgressView(value: progress).tint(.green)
        }
      }.monospacedDigit()
    }
  }
}
