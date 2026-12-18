import CompanionTypes
import CoreImage.CIFilterBuiltins
import SwiftUI
import UniformTypeIdentifiers

private struct RecipeActions<Content: View>: View {
  @Environment(\.dynamicTypeSize) private var typeSize
  @ViewBuilder var content: () -> Content

  var body: some View {
    let layout =
      typeSize.isAccessibilitySize
      ? AnyLayout(VStackLayout(spacing: 12)) : AnyLayout(HStackLayout(spacing: 12))
    return layout { content() }.buttonStyle(.bordered).controlSize(.large)
  }
}

struct SettingPhoto: View {
  let id: UInt32
  private static let cache = NSCache<NSNumber, CGImage>()
  private var image: CGImage? {
    let key = NSNumber(value: id)
    if let cached = Self.cache.object(forKey: key) { return cached }
    guard
      let url = Bundle.main.url(
        forResource: String(id), withExtension: "webp", subdirectory: "Studio"),
      let source = CGImageSourceCreateWithURL(url as CFURL, nil),
      let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
    else { return nil }
    Self.cache.setObject(image, forKey: key, cost: image.bytesPerRow * image.height)
    return image
  }

  var body: some View {
    Color.clear.overlay {
      if let image { Image(decorative: image, scale: 1).resizable().scaledToFill() }
    }.clipped().accessibilityHidden(true)
  }
}

struct SettingThumbnail: View {
  let photo: UInt32?
  var film = false
  var size: CGFloat = 52
  var body: some View {
    Group {
      if let photo {
        SettingPhoto(id: photo)
      } else {
        Color.white.opacity(0.08).overlay {
          Image(systemName: film ? "film" : "camera.filters").foregroundStyle(.secondary)
        }
      }
    }.frame(width: size, height: size).clipShape(.rect(cornerRadius: size * 0.2))
  }
}

struct Recipes: View {
  @EnvironmentObject private var session: Session
  @State private var picking = false
  let browser: Browser

  private var actions: some View {
    Group {
      Button("Import", systemImage: "square.and.arrow.down") { picking = true }
        .keyboardShortcut("i", modifiers: .command)
      Button("New Custom Setting", systemImage: "plus") { session.recipe(.new) }
        .keyboardShortcut("n", modifiers: .command)
    }.disabled(!browser.ready || browser.busy)
  }

  var body: some View {
    Group {
      ScrollView {
        VStack(alignment: .leading, spacing: 0) {
          ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
              ForEach(browser.filters, id: \.self) { filter in
                let selected = browser.filter == filter
                Button {
                  session.recipe(.filter(id: filter))
                } label: {
                  Text(filter).font(.subheadline.weight(.medium))
                    .foregroundStyle(selected ? .black : .white)
                    .padding(.horizontal, 14).padding(.vertical, 9)
                    .background(selected ? Color.white : Color(white: 0.14), in: Capsule())
                    .frame(minHeight: 44)
                }.buttonStyle(.plain)
                  .accessibilityAddTraits(selected ? .isSelected : [])
              }
            }
          }
          HStack {
            Text("\(browser.rows.count) settings").foregroundStyle(.secondary)
            Spacer()
            if session.view.selected != nil { CameraPicker() }
          }.font(.subheadline).padding(.vertical, 12)
          if let error = browser.error { Text(error).foregroundStyle(.orange) }
          LazyVStack(spacing: 0) {
            ForEach(browser.rows, id: \.id) { row in
              Button {
                session.recipe(.open(id: row.id))
              } label: {
                HStack(spacing: 12) {
                  SettingThumbnail(photo: row.photo, film: row.film)
                  VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 5) {
                      Text(row.title).font(.body.weight(.medium))
                      if row.protected {
                        Image(systemName: "lock.fill").font(.caption2).foregroundStyle(.secondary)
                          .accessibilityLabel("Protected")
                      }
                    }
                    Text(row.subtitle).foregroundStyle(.secondary).font(.subheadline)
                  }
                  Spacer(minLength: 2)
                  if row.current {
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(.yellow)
                      .accessibilityLabel("Current")
                  }
                  Image(systemName: "iphone").accessibilityLabel("On this device")
                    .foregroundStyle(.secondary)
                  Image(systemName: "camera").opacity(row.onCamera ? 1 : 0)
                    .accessibilityLabel("On camera").accessibilityHidden(!row.onCamera)
                }
                .padding(.vertical, 10).contentShape(Rectangle())
              }.buttonStyle(.plain).accessibilityIdentifier("setting-\(row.id)")
              Divider().padding(.leading, 64)
            }
            if browser.rows.isEmpty {
              ContentUnavailableView("No custom settings", systemImage: "camera.filters")
            }
          }
        }.frame(maxWidth: 680).padding(.horizontal, 20).frame(maxWidth: .infinity)
      }
      .searchable(
        text: Binding(get: { browser.query }, set: { session.recipe(.search(text: $0)) }),
        prompt: "Search settings, films and authors"
      )
      .toolbar { actions }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background(.black)
    .fileImporter(
      isPresented: $picking,
      allowedContentTypes: [.json, UTType(filenameExtension: "jsn") ?? .data]
    ) { result in
      switch result {
      case .success(let url): session.importRecipe(url)
      case .failure(let error): session.recipe(.failure(message: error.localizedDescription))
      }
    }
    .navigationTitle("Library")
  }
}

struct SettingDetail: View {
  @EnvironmentObject private var session: Session
  var body: some View {
    let browser = session.view.settings
    if let detail = browser.detail {
      ScrollView {
        VStack(alignment: .leading, spacing: 18) {
          if let photo = detail.photo {
            SettingPhoto(id: photo).aspectRatio(2.1, contentMode: .fit)
              .clipShape(.rect(cornerRadius: 20))
          }
          if let action = session.view.apply {
            VStack(alignment: .leading, spacing: 14) {
              HStack {
                if session.view.selected != nil { CameraPicker() }
                Spacer()
                Text(detail.credit).font(.subheadline).foregroundStyle(.secondary)
              }
              let button = Button {
                session.send(action.event)
              } label: {
                HStack {
                  if action.enabled {
                    Label(action.title, systemImage: action.symbol)
                  } else {
                    ProgressView().controlSize(.small)
                    Text(action.title)
                  }
                }.frame(maxWidth: .infinity)
              }.disabled(!action.enabled).controlSize(.large)
              if action.current {
                button.buttonStyle(.bordered)
                  .accessibilityHint("Clears the current custom setting")
              } else {
                button.buttonStyle(.borderedProminent)
              }
            }
          }
          if let issue = session.view.issue {
            Text(issue).font(.subheadline).foregroundStyle(.orange)
          }
          if session.view.apply == nil && !detail.credit.isEmpty {
            Text(detail.credit).font(.subheadline).foregroundStyle(.secondary)
          }
          if !detail.description.isEmpty { Text(detail.description) }
          if let error = browser.error { Text(error).foregroundStyle(.orange) }
          VStack(spacing: 0) {
            ForEach(detail.fields, id: \.key) { field in
              if field.key != detail.fields.first?.key { Divider() }
              setting(field).frame(minHeight: 46).padding(.vertical, 2)
            }
          }
          .padding(.horizontal, 16)
          .background(Color.white.opacity(0.095), in: .rect(cornerRadius: 22))
          if let export = detail.export { RecipeShare(export: export) }
        }
        .frame(maxWidth: 560)
        .padding(.horizontal, 20).padding(.vertical, 12).padding(.bottom, 24)
        .frame(maxWidth: .infinity)
      }
      .background(.black)
      .scrollDismissesKeyboard(.interactively)
      .navigationTitle(detail.title)
      .navigationBarBackButtonHidden(detail.editing)
      .toolbar {
        #if DEBUG
          if session.studio && !detail.editing {
            ToolbarItem(placement: .primaryAction) {
              Menu {
                Button("Reset Scenario", systemImage: "arrow.counterclockwise") {
                  session.resetStudio()
                }.disabled(!session.view.canReset)
                Picker("Camera reply", selection: $session.outcome) {
                  Text("Success").tag(Outcome.confirmed)
                  Text("Reject").tag(Outcome.rejected)
                  Text("Timeout").tag(Outcome.timedOut)
                  Text("Disconnect").tag(Outcome.disconnected)
                }
              } label: {
                Label("Design Studio", systemImage: "hammer")
              }
            }
            #if compiler(>=6.2)
              if #available(iOS 26, macOS 26, *), detail.remix != nil {
                ToolbarSpacer(.fixed, placement: .primaryAction)
              }
            #endif
          }
        #endif
        if detail.editing {
          ToolbarItem(placement: .cancellationAction) {
            Button("Cancel") { session.recipe(.cancel) }.disabled(browser.busy)
          }
          ToolbarItem(placement: .confirmationAction) {
            Button("Done") { session.recipe(.save) }.disabled(!detail.canSave)
          }
        } else {
          ToolbarItemGroup(placement: .primaryAction) {
            if let remix = detail.remix {
              Button(remix) { session.recipe(.remix) }
            }
            if let edit = detail.edit {
              Button(edit) { session.recipe(.edit) }.keyboardShortcut("e", modifiers: .command)
            }
          }
        }
      }
    }
  }

  @ViewBuilder private func setting(_ field: CompanionTypes.Field) -> some View {
    let value = Binding(
      get: { field.value }, set: { session.recipe(.change(key: field.key, value: $0)) })
    if field.editable && field.choices.isEmpty {
      LabeledContent(field.label) {
        TextField("", text: value).accessibilityLabel(field.label).textFieldStyle(.plain)
          .multilineTextAlignment(.trailing)
          .accessibilityIdentifier(field.key)
      }
    } else if field.editable {
      LabeledContent(field.label) {
        Picker(field.label, selection: value) {
          ForEach(field.choices, id: \.value) { Text($0.title).tag($0.value) }
        }.pickerStyle(.menu).labelsHidden().accessibilityIdentifier(field.key)
      }
    } else if field.key == "source_url", let url = URL(string: field.value),
      ["https", "http"].contains(url.scheme?.lowercased() ?? ""), let host = url.host
    {
      LabeledContent(field.label) {
        Link(destination: url) { Label(host, systemImage: "arrow.up.right") }
      }
    } else {
      LabeledContent(field.label, value: field.display).monospacedDigit()
    }
  }
}

private struct RecipeFile: Transferable {
  let content: String
  let filename: String
  static var transferRepresentation: some TransferRepresentation {
    DataRepresentation(exportedContentType: .json) { file in Data(file.content.utf8) }
      .suggestedFileName { $0.filename }
  }
}

private struct RecipeShare: View {
  @Environment(\.displayScale) private var scale
  let export: Export
  @State private var symbol: CGImage?

  var body: some View {
    VStack(spacing: 16) {
      RecipeActions {
        if let symbol {
          let image = Image(decorative: symbol, scale: 1)
          ShareLink(item: image, preview: SharePreview(export.filename, image: image)) {
            Label("Share QR", systemImage: "qrcode").frame(maxWidth: .infinity)
          }
        } else if export.link != nil {
          Button {
          } label: {
            Label("Share QR", systemImage: "qrcode").frame(maxWidth: .infinity)
          }.disabled(true)
        }
        ShareLink(
          item: RecipeFile(content: export.content, filename: export.filename),
          preview: SharePreview(export.filename)
        ) {
          Label("Share JSON", systemImage: "square.and.arrow.up").frame(maxWidth: .infinity)
        }
      }
      if export.link != nil {
        GeometryReader { proxy in
          ZStack {
            Color.white
            if let symbol {
              let modules = CGFloat(symbol.width) / 12
              let extent = floor(max(0, proxy.size.width - 12) * scale / modules) * modules / scale
              Image(decorative: symbol, scale: 1).interpolation(.none).resizable().frame(
                width: extent, height: extent)
            }
          }.clipShape(.rect(cornerRadius: 20))
        }.aspectRatio(1, contentMode: .fit)
          .accessibilityElement().accessibilityLabel("Share QR").accessibilityIdentifier("recipeQR")
      }
    }.task(id: export.link) { symbol = export.link.flatMap(Self.generate) }
  }

  static func generate(_ link: String) -> CGImage? {
    let generator = CIFilter.qrCodeGenerator()
    generator.message = Data(link.utf8)
    generator.correctionLevel = "M"
    guard let output = generator.outputImage else { return nil }
    let margin = output.extent.insetBy(dx: -4, dy: -4)
    let code = output.composited(over: CIImage(color: .white)).cropped(to: margin)
      .transformed(by: CGAffineTransform(scaleX: 12, y: 12))
    return CIContext().createCGImage(code, from: code.extent)
  }
}
