import CompanionTypes
import SwiftUI

@main struct Companion: App {
  @StateObject private var session = Session()
  var body: some Scene {
    WindowGroup {
      Root().environmentObject(session).preferredColorScheme(.dark)
        .task { session.start() }
        #if os(macOS)
          .frame(minWidth: 460, minHeight: 570)
        #endif
    }
  }
}

struct Root: View {
  @EnvironmentObject var session: Session
  var body: some View {
    TabView(selection: Binding(get: { session.view.tab }, set: { session.send(.navigate($0)) })) {
      ForEach(session.view.destinations, id: \.tab) { destination in
        content(destination).tabItem {
          Label(destination.title, systemImage: destination.symbol)
        }.tag(destination.tab)
      }
    }.reviewAccessory(session)
  }

  @ViewBuilder private func content(_ destination: Destination) -> some View {
    switch destination.tab {
    case .camera:
      NavigationStack {
        if let camera = session.view.preview {
          Dashboard(camera: camera)
        } else {
          CameraHome().navigationTitle(destination.title)
        }
      }
    case .record:
      NavigationStack {
        ContentUnavailableView(
          "Live View", systemImage: "camera.viewfinder",
          description: Text("Remote shooting isn’t available for this connection.")
        )
        .navigationTitle(destination.title)
      }
    case .review:
      NavigationStack {
        if let camera = session.view.preview {
          Gallery(camera: camera)
        } else {
          Review().navigationTitle(destination.title)
        }
      }
    case .settings: CameraSettings()
    }
  }
}

struct CameraPicker: View {
  @EnvironmentObject private var session: Session
  var body: some View {
    if let selected = session.view.selected {
      Menu {
        Picker(
          "Camera", selection: Binding(get: { selected }, set: { session.send(.selectCamera($0)) })
        ) {
          ForEach(session.view.cameras, id: \.self) { Text($0).tag($0) }
        }
      } label: {
        HStack(spacing: 6) {
          Text(selected).fontWeight(.semibold)
          Image(systemName: "chevron.down").font(.caption.bold())
        }
      }.foregroundStyle(.primary).accessibilityLabel("Camera, " + selected)
    }
  }
}

private struct CameraHome: View {
  @EnvironmentObject var session: Session
  var body: some View {
    let v = session.view.connection
    List { controls(v) }
      .scrollContentBackground(.hidden).background(.black)
      .navigationDestination(
        isPresented: Binding(
          get: { v.pairing }, set: { if !$0 { session.connect(.cancelPairing) } })
      ) {
        PairCamera(entry: session.entry)
      }
  }

  // These PNGs are rendered by the build phase outside the asset catalog.
  private static let artwork: [String: Image] = {
    var images: [String: Image] = [:]
    for name in ["X70", "X100T"] {
      guard let url = Bundle.main.url(forResource: name, withExtension: "png") else { continue }
      #if os(macOS)
        if let image = NSImage(contentsOf: url) { images[name] = Image(nsImage: image) }
      #else
        if let image = UIImage(contentsOfFile: url.path) { images[name] = Image(uiImage: image) }
      #endif
    }
    return images
  }()

  @ViewBuilder private func controls(_ v: ConnectionScreen) -> some View {
    Section {
      VStack(alignment: .leading, spacing: 8) {
        if let name = v.illustration, let image = Self.artwork[name] {
          image.renderingMode(.original).resizable().scaledToFit()
            .frame(height: 108).frame(maxWidth: .infinity).accessibilityHidden(true)
        }
        Text(v.displayName).font(.title2.bold()).accessibilityAddTraits(.isHeader)
        if let transfer = v.delivery.current {
          TransferProgress(transfer: transfer)
        } else {
          Text(v.status).foregroundStyle(.secondary)
          if v.progress > 0 && v.progress < 1 { ProgressView(value: v.progress) }
        }
      }.padding(.vertical, 8)
      if let issue = v.issue { Text(issue).foregroundStyle(.orange) }
      if let issue = v.delivery.issue, issue != v.issue {
        Text(issue).foregroundStyle(.orange)
      }
      if let contact = v.delivery.lastContactMs {
        LabeledContent("Last contact", value: timestamp(contact))
      }
      if let peer = v.delivery.peer {
        LabeledContent("Authenticated peer", value: peer)
      }
    }
    Section {
      if v.paired || v.stockSelected {
        Picker(
          "Connection",
          selection: Binding(
            get: { v.stockSelected }, set: { session.connect(.selectStock($0)) })
        ) {
          Text("Fujimod · Wi-Fi").tag(false)
          Text("PC AUTO SAVE").tag(true)
        }.pickerStyle(.segmented).disabled(!v.canSelectStock)
      }
      if !v.paired {
        LabeledContent("Camera address") {
          TextField(
            v.delivery.peer ?? "Automatic",
            text: Binding(
              get: { v.delivery.address }, set: { session.connect(.editAddress($0)) })
          ).multilineTextAlignment(.trailing).autocorrectionDisabled()
            .disabled(!v.canSetup)
            #if os(iOS)
              .textInputAutocapitalization(.never)
            #endif
        }
      }
      Button(v.primary) { session.connect(v.action) }.disabled(!v.enabled)
      if v.canChoose {
        Toggle(
          "Choose photos",
          isOn: Binding(get: { v.choose }, set: { session.connect(.browse(.choose(enabled: $0))) }))
      }
      ForEach(v.setup, id: \.title) { item in
        Button(role: item.destructive ? .destructive : nil) {
          session.connect(item.event)
        } label: {
          if case .pair = item.event {
            Label(item.title, systemImage: "qrcode")
          } else {
            Text(item.title)
          }
        }.disabled(!v.canSetup)
      }
    } header: {
      if !v.paired && !v.stockSelected { Text("PC AUTO SAVE") }
    }
    Section {
      Toggle(
        "Geotag on Import",
        isOn: Binding(get: { v.tracking }, set: { _ in session.connect(.geotag) }))
    }
    if !v.recovery.isEmpty {
      Section("Interrupted Imports") {
        Button("Check Photos") { session.connect(.check) }
        ForEach(v.recovery, id: \.token) { row in
          Button("Allow Reimport of " + row.filename) { session.connect(.retry(row.token)) }
        }
      }
    }
    if !v.delivery.history.isEmpty {
      Section("Connection History") {
        ForEach(v.delivery.history.indices, id: \.self) { index in
          let entry = v.delivery.history[index]
          VStack(alignment: .leading, spacing: 4) {
            Text(entry.title).font(.headline)
            if !entry.detail.isEmpty { Text(entry.detail).font(.subheadline) }
            Text(timestamp(entry.timeMs)).font(.caption).foregroundStyle(.secondary)
          }.padding(.vertical, 2)
        }
      }
    }
  }

  private func timestamp(_ milliseconds: UInt64) -> String {
    Date(timeIntervalSince1970: Double(milliseconds) / 1000)
      .formatted(date: .abbreviated, time: .standard)
  }
}

private struct TransferProgress: View {
  let transfer: PhotoTransfer

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      Text(transfer.status).font(.headline)
      ProgressView(value: transfer.photoProgress) {
        Text("Photo")
      } currentValueLabel: {
        Text("\(bytes(transfer.received)) of \(bytes(transfer.size))")
      }
      HStack {
        if let rate = transfer.kilobytesPerSecond {
          Text("\(rate.formatted()) KB/s")
        }
        Spacer()
        if let seconds = transfer.remainingSeconds {
          let duration = Duration.seconds(Int64(seconds))
          Text("\(duration.formatted(.units(allowed: [.hours, .minutes, .seconds]))) remaining")
        }
      }.font(.caption).foregroundStyle(.secondary)
      ProgressView(value: transfer.queueProgress) {
        Text("Queue")
      } currentValueLabel: {
        Text("\(transfer.completed) of \(transfer.total) complete")
      }
    }.monospacedDigit()
  }

  private func bytes(_ count: UInt32) -> String {
    ByteCountFormatter.string(fromByteCount: Int64(count), countStyle: .file)
  }
}

private struct PairCamera: View {
  @EnvironmentObject var session: Session
  @ObservedObject var entry: PairingEntry
  var body: some View {
    Form {
      if let image = entry.image {
        Image(decorative: image, scale: 1).interpolation(.none).resizable().scaledToFit()
        Button("Save Pairing") { session.connect(.savePairing) }
      } else {
        TextField("Hotspot name", text: $entry.name)
        SecureField("Password", text: $entry.password)
        Button("Show QR Code") { session.connect(.showCode) }
      }
      if let issue = session.view.connection.issue { Text(issue).foregroundStyle(.orange) }
    }.formStyle(.grouped).navigationTitle("Pair Camera")
      .onAppear { entry.restoreHotspot() }
  }
}

private struct CameraSettings: View {
  @EnvironmentObject var session: Session
  @Environment(\.dynamicTypeSize) private var typeSize
  private var path: [SettingsRoute] { session.view.settingsPath }
  var body: some View {
    NavigationStack(
      path: Binding(
        get: { path },
        set: { next in
          for _ in next.count..<max(next.count, path.count) { session.send(.back) }
        })
    ) {
      List {
        Section {
          Button {
            session.send(.openLibrary)
          } label: {
            HStack {
              Label("Library", systemImage: "books.vertical")
              Spacer()
              Text(session.view.settings.total.formatted()).foregroundStyle(.secondary)
              Image(systemName: "chevron.forward").font(.caption.bold()).foregroundStyle(.tertiary)
            }.foregroundStyle(.primary).contentShape(Rectangle())
          }.buttonStyle(.plain).accessibilityLabel("Library")
            .accessibilityValue(session.view.settings.total.formatted())
        }
        if !session.view.favorites.isEmpty {
          Section("Custom Settings") {
            LazyVGrid(
              columns: [
                GridItem(.adaptive(minimum: typeSize.isAccessibilitySize ? 300 : 158), spacing: 8)
              ], spacing: 8
            ) {
              ForEach(session.view.favorites, id: \.slot) { favorite in
                Button {
                  if let id = favorite.id { session.recipe(.open(id: id)) }
                } label: {
                  HStack(spacing: 8) {
                    SettingThumbnail(photo: favorite.photo, size: 42)
                    VStack(alignment: .leading, spacing: 3) {
                      Text(favorite.slot).font(.caption.bold().monospacedDigit())
                        .foregroundStyle(
                          favorite.id != nil && session.view.current == favorite.id
                            ? Color.yellow : .secondary)
                      Text(favorite.value).font(.subheadline.weight(.medium)).minimumScaleFactor(
                        0.87)
                    }
                    Spacer(minLength: 0)
                  }.padding(8).frame(maxWidth: .infinity, minHeight: 64)
                    .background(Color(white: 0.105), in: .rect(cornerRadius: 16))
                }.buttonStyle(.plain).disabled(favorite.id == nil)
                  .accessibilityIdentifier(favorite.slot)
              }
            }.listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
          }
        }
      }.scrollContentBackground(.hidden).background(.black)
        .navigationTitle("Settings")
        .toolbar {
          if session.view.selected != nil {
            #if os(iOS)
              ToolbarItem(placement: .topBarLeading) { CameraPicker() }
            #else
              ToolbarItem(placement: .navigation) { CameraPicker() }
            #endif
          }
        }
        .navigationDestination(for: SettingsRoute.self) { page in
          switch page {
          case .library: Recipes(browser: session.view.settings)
          case .detail: SettingDetail()
          }
        }
    }
  }
}
