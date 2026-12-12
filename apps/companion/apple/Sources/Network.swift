import Foundation

// Prompt during setup. Waiting for incoming unicast by itself doesn't request access.
// TN3179 recommends connecting UDP to a local address. No datagram is sent.
func requestLocalNetworkAccess() {
  #if !targetEnvironment(simulator)
    var list: UnsafeMutablePointer<ifaddrs>?
    guard getifaddrs(&list) == 0, let first = list else { return }
    defer { freeifaddrs(first) }
    for item in sequence(first: first, next: { $0.pointee.ifa_next }) {
      let interface = item.pointee
      let required = UInt32(IFF_UP | IFF_BROADCAST)
      guard interface.ifa_flags & required == required,
        let address = interface.ifa_addr, address.pointee.sa_family == AF_INET
      else { continue }
      var local = address.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee }
      local.sin_port = UInt16(51540).bigEndian
      let fd = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP)
      guard fd >= 0 else { continue }
      defer { _ = close(fd) }
      withUnsafePointer(to: &local) { pointer in
        pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
          _ = Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
        }
      }
    }
  #endif
}
