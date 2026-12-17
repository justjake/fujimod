import SwiftUI

// System handles stay native. Crux decides when an import starts and ends.
@MainActor final class TransferRuntime {
  private(set) var request: UInt64?
  #if os(iOS)
    private var task = UIBackgroundTaskIdentifier.invalid
  #else
    private var activity: NSObjectProtocol?
  #endif

  func begin(_ id: UInt64, expired: @escaping (UInt64) -> Void) {
    if let request { end(request) }
    request = id
    #if os(iOS)
      task = UIApplication.shared.beginBackgroundTask(withName: "Save camera photos") {
        [weak self] in
        guard let self, self.request == id else { return }
        self.end(id)
        expired(id)
      }
      Diagnostics.shared.record("backgroundTask", ["granted": task == .invalid ? 0 : 1])
      if task == .invalid {
        request = nil
        expired(id)
      }
    #else
      activity = ProcessInfo.processInfo.beginActivity(
        options: .userInitiatedAllowingIdleSystemSleep, reason: "Save camera photos")
    #endif
  }

  func end(_ id: UInt64) {
    guard request == id else { return }
    request = nil
    #if os(iOS)
      if task != .invalid {
        UIApplication.shared.endBackgroundTask(task)
        task = .invalid
      }
    #else
      if let activity { ProcessInfo.processInfo.endActivity(activity) }
      activity = nil
    #endif
  }
}
