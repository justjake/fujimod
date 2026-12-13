import CompanionTypes
import Foundation

// The file is opaque to the shell. Only a completed atomic write acknowledges a save.
actor RecipeFiles {
  private let file: URL
  init(folder: URL = Library.folder) {
    file = folder.appending(path: "recipes.json")
  }
  func load() -> LibraryEvent {
    do {
      return .loaded(content: try String(contentsOf: file, encoding: .utf8), error: nil)
    } catch CocoaError.fileReadNoSuchFile { return .loaded(content: nil, error: nil) } catch {
      return .loaded(content: nil, error: error.localizedDescription)
    }
  }
  func save(_ request: UInt64, content: String) -> LibraryEvent {
    do {
      try FileManager.default.createDirectory(
        at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
      try Data(content.utf8).write(to: file, options: .atomic)
      return .saved(request: request, error: nil)
    } catch { return .saved(request: request, error: error.localizedDescription) }
  }
  func read(_ url: URL) -> LibraryEvent {
    let scoped = url.startAccessingSecurityScopedResource()
    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
    do {
      let handle = try FileHandle(forReadingFrom: url)
      defer { try? handle.close() }
      let limit = 1 << 20
      let data = try handle.read(upToCount: limit + 1) ?? Data()
      guard data.count <= limit else { throw CocoaError(.fileReadTooLarge) }
      guard let content = String(data: data, encoding: .utf8) else {
        throw CocoaError(.fileReadInapplicableStringEncoding)
      }
      return .imported(filename: url.lastPathComponent, content: content)
    } catch { return .failure(message: error.localizedDescription) }
  }
}
