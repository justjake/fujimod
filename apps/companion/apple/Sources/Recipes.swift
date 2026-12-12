import CoreImage.CIFilterBuiltins
import SwiftUI
import UniformTypeIdentifiers

private struct RecipeActions<Content: View>: View {
  @Environment(\.dynamicTypeSize) private var typeSize
  @ViewBuilder var content: () -> Content

  private var buttons: some View {
    let layout =
      typeSize.isAccessibilitySize
      ? AnyLayout(VStackLayout(spacing: 12)) : AnyLayout(HStackLayout(spacing: 12))
    return layout { content() }.buttonBorderShape(.capsule).controlSize(.large)
  }

  @ViewBuilder var body: some View {
    #if compiler(>=6.2)
      if #available(iOS 26, macOS 26, *) {
        buttons.buttonStyle(.glass)
      } else {
        buttons.buttonStyle(.bordered)
      }
    #else
      buttons.buttonStyle(.bordered)
    #endif
  }
}

struct Recipes: View {
  @EnvironmentObject private var session: Session
  @State private var picking = false
  let browser: RecipeBrowser

  private var actions: some View {
    Group {
      Button(browser.import, systemImage: "square.and.arrow.down") { picking = true }
        .keyboardShortcut("i", modifiers: .command)
      Button(browser.create, systemImage: "plus") { session.recipe(.new) }
        .keyboardShortcut("n", modifiers: .command)
    }.disabled(!browser.ready || browser.busy)
  }

  var body: some View {
    Group {
      if browser.showWelcome {
        ContentUnavailableView {
          Label(browser.error ?? browser.empty, systemImage: "camera.filters")
        } actions: {
          if browser.ready {
            RecipeActions { actions }.padding(.top, 12)
          }
        }
      } else {
        List {
          if let error = browser.error { Text(error).foregroundStyle(.red) }
          if !browser.slots.isEmpty {
            Section(browser.favorites) {
              ForEach(browser.slots, id: \.self) { slot in
                LabeledContent(slot, value: browser.unavailable).monospacedDigit()
              }
            }
          }
          Section {
            ForEach(browser.rows) { row in
              Button {
                session.recipe(.open(id: row.id))
              } label: {
                HStack(spacing: 14) {
                  Image(systemName: row.film ? "film" : "camera.filters")
                    .font(.title2).foregroundStyle(.secondary).frame(width: 30)
                  VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                      Text(row.title).font(.headline)
                      if row.protected {
                        Image(systemName: "lock.fill").font(.caption).foregroundStyle(.secondary)
                      }
                    }
                    Text(row.subtitle).foregroundStyle(.secondary).font(.subheadline)
                    if !row.credit.isEmpty {
                      Text(row.credit).font(.caption).foregroundStyle(.secondary)
                    }
                  }
                  Spacer()
                  Image(systemName: "chevron.forward").font(.caption.bold()).foregroundStyle(
                    .tertiary)
                }.padding(.vertical, 5).contentShape(Rectangle())
              }.buttonStyle(.plain)
            }
            if browser.rows.isEmpty { Text(browser.empty).foregroundStyle(.secondary) }
          } header: {
            HStack {
              Text(browser.library)
              Spacer()
              Menu {
                Picker(
                  browser.library,
                  selection: Binding(
                    get: { browser.filter }, set: { session.recipe(.filter(id: $0)) })
                ) {
                  ForEach(browser.filters, id: \.self) { Text($0).tag($0) }
                }
              } label: {
                Label(browser.filter, systemImage: "line.3.horizontal.decrease.circle")
              }.textCase(nil)
            }
          }
        }
        .scrollContentBackground(.hidden)
        .searchable(
          text: Binding(get: { browser.query }, set: { session.recipe(.search(text: $0)) }),
          prompt: browser.search
        )
        .toolbar { actions }
      }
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
    .navigationDestination(
      isPresented: Binding(
        get: { browser.detail != nil }, set: { if !$0 { session.recipe(.close) } })
    ) {
      RecipePage()
    }
  }
}

private struct RecipePage: View {
  @EnvironmentObject private var session: Session
  var body: some View {
    if let browser = session.view.recipes, let detail = browser.detail {
      ScrollView {
        VStack(alignment: .leading, spacing: 18) {
          if !detail.credit.isEmpty {
            Text(detail.credit).font(.headline).foregroundStyle(.secondary)
          }
          if !detail.description.isEmpty { Text(detail.description) }
          if let error = browser.error { Text(error).foregroundStyle(.red) }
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
        if detail.editing {
          ToolbarItem(placement: .cancellationAction) {
            Button(detail.cancel) { session.recipe(.cancel) }.disabled(browser.busy)
          }
          ToolbarItem(placement: .confirmationAction) {
            Button(detail.done) { session.recipe(.save) }.disabled(!detail.canSave)
          }
        } else if let edit = detail.edit {
          ToolbarItem(placement: .primaryAction) {
            Button(edit) { session.recipe(.edit) }.keyboardShortcut("e", modifiers: .command)
          }
        }
      }
    }
  }

  @ViewBuilder private func setting(_ field: RecipeBrowser.Field) -> some View {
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
  let export: RecipeBrowser.Export
  @State private var symbol: CGImage?

  var body: some View {
    VStack(spacing: 16) {
      RecipeActions {
        if let symbol {
          let image = Image(decorative: symbol, scale: 1)
          ShareLink(item: image, preview: SharePreview(export.filename, image: image)) {
            Label(export.qr, systemImage: "qrcode").frame(maxWidth: .infinity)
          }
        } else if export.link != nil {
          Button {
          } label: {
            Label(export.qr, systemImage: "qrcode").frame(maxWidth: .infinity)
          }.disabled(true)
        }
        ShareLink(
          item: RecipeFile(content: export.content, filename: export.filename),
          preview: SharePreview(export.filename)
        ) {
          Label(export.json, systemImage: "square.and.arrow.up").frame(maxWidth: .infinity)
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
          .accessibilityElement().accessibilityLabel(export.qr).accessibilityIdentifier("recipeQR")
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
