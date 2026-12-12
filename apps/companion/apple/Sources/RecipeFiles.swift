import Foundation

enum RecipeEvent: Encodable, Sendable {
  case loaded(content: String?, error: String?)
  case imported(filename: String, content: String)
  case failure(message: String)
  case search(text: String)
  case filter(id: String)
  case open(id: UInt64)
  case new, edit, cancel, close, save
  case change(key: String, value: String)
  case saved(request: UInt64, error: String?)
}

struct RecipeBrowser: Decodable {
  let slots: [String]
  let favorites, unavailable: String
  let showWelcome: Bool
  let library, create, `import`, empty, query, search, filter: String
  let filters: [String]
  let ready, busy: Bool
  let error: String?
  let rows: [Row]
  let detail: Detail?

  struct Row: Decodable, Identifiable {
    let id: UInt64
    let title, subtitle, credit: String
    let protected, film: Bool
  }
  struct Detail: Decodable {
    let title, credit, description, cancel, done: String
    let edit: String?
    let canSave, editing: Bool
    let fields: [Field]
    let export: Export?
  }
  struct Field: Decodable {
    let key, label, value, display: String
    let editable: Bool
    let choices: [Choice]
    struct Choice: Decodable {
      let title, value: String
    }
  }
  struct Export: Decodable {
    let filename, content, qr, json: String
    let link: String?
  }
}

// The file is opaque to the shell. Only a completed atomic write acknowledges a save.
actor RecipeFiles {
  private let file: URL
  init(folder: URL = Library.folder) {
    file = folder.appending(path: "recipes.json")
  }
  func load() -> RecipeEvent {
    do {
      return .loaded(content: try String(contentsOf: file, encoding: .utf8), error: nil)
    } catch CocoaError.fileReadNoSuchFile { return .loaded(content: nil, error: nil) } catch {
      return .loaded(content: nil, error: error.localizedDescription)
    }
  }
  func save(_ request: UInt64, content: String) -> RecipeEvent {
    do {
      try FileManager.default.createDirectory(
        at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
      try Data(content.utf8).write(to: file, options: .atomic)
      return .saved(request: request, error: nil)
    } catch { return .saved(request: request, error: error.localizedDescription) }
  }
  func read(_ url: URL) -> RecipeEvent {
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
