import CompanionTypes
import SwiftUI

@main struct Companion: App {
  @StateObject private var session = Session()
  var body: some Scene {
    WindowGroup {
      Root().environmentObject(session)
        .preferredColorScheme(session.view.tab == .camera && session.view.preview == nil ? nil : .dark)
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
      .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
        TransferStatus.shared.foreground()
      }
      .onOpenURL { url in
        if url == DeliveryActivity.cameraURL { session.send(.navigate(.camera)) }
      }
      .onChange(of: session.view.connection.paired) { _, paired in
        if !paired { TransferStatus.shared.reset() }
      }
      .onChange(of: session.view.connection.displayName, initial: true) { _, name in
        TransferStatus.shared.camera = name == "Fujimod" ? "X70" : name
      }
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
  @ObservedObject private var log = ConnectionLog.shared
  @ObservedObject private var pc = PCImport.shared
  #if DEBUG && targetEnvironment(simulator)
  @State private var reviewHistory = UserDefaults.standard.bool(forKey: "ShowHistory")
  #endif
  @AppStorage("RemoteDiagnostics") private var remote = Diagnostics.configured
  @AppStorage("TraceDelivery") private var tracing = false
  @AppStorage("LastDelivery") private var lastDelivery = 0.0
  @EnvironmentObject var session: Session
  var body: some View {
    let v = session.view.connection
    List { controls(v) }
      .listSectionSpacing(16)
      .scrollDismissesKeyboard(.immediately)
      #if DEBUG && targetEnvironment(simulator)
      .onAppear {
        if UserDefaults.standard.bool(forKey: "PCPreview") && session.view.connection.paired { session.selectMode(.pcAutoSave) }
      }
      #endif
      .toolbar {
        ToolbarItem(placement: .topBarTrailing) {
          Text("Build " + (Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "—"))
            .font(.subheadline.weight(.semibold)).monospacedDigit().foregroundStyle(.primary).padding(.horizontal, 8)
            .fixedSize()
        }
      }
      #if DEBUG && targetEnvironment(simulator)
      .navigationDestination(isPresented: $reviewHistory) { ConnectionHistory() }
      #endif
      .navigationDestination(
        isPresented: Binding(
          get: { v.pairing }, set: { if !$0 { session.connect(.cancelPairing) } })
      ) {
        PairCamera(entry: session.entry)
      }
  }

  private static let images: [String: UIImage] = {
    var result = [String: UIImage]()
    for name in ["X70", "X100T"] {
      if let path = Bundle.main.path(forResource: name, ofType: "png") {
        result[name] = UIImage(contentsOfFile: path)
      }
    }
    return result
  }()

  private func artwork(_ v: ConnectionScreen) -> String? {
    let model = (v.illustration ?? v.displayName).uppercased()
      .replacingOccurrences(of: ".PNG", with: "")
      .filter { $0.isLetter || $0.isNumber }
    for name in ["X70", "X100T"] where model == name || model == "FUJIFILM" + name {
      return name
    }
    return model.contains("X70") || (session.hasQR && (model == "FUJIMOD" || v.camera == nil)) ? "X70" : nil
  }

  @ViewBuilder private func controls(_ v: ConnectionScreen) -> some View {
    let failure = v.paired ? log.pairingFailure : nil
    Section {
      VStack(spacing: 6) {
        if let name = artwork(v),
           let art = Self.images[name] {
          Image(uiImage: art).renderingMode(.original).resizable().scaledToFit()
            .frame(height: 112)
            .shadow(color: .black.opacity(0.18), radius: 8, y: 5)
            .padding(.bottom, 4).accessibilityHidden(true)
        }
        Text(!v.paired && v.camera == nil && session.hasQR ? "X70" : (v.paired && v.displayName == "Fujimod" ? "X70" : v.displayName)).font(.title2.bold()).accessibilityAddTraits(.isHeader)
        if failure != nil {
          Label("Pairing Failed", systemImage: "exclamationmark.triangle.fill")
            .font(.headline).foregroundStyle(.orange)
        } else {
          Text(session.switching ? "Switching…" : (!v.paired ? pc.status(v.status) : v.status)).font(.subheadline).foregroundStyle(.secondary)
        }
      }
      .multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.vertical, 4)
      .listRowBackground(Color.clear)
    }
    if session.hasQR {
      Picker("Transfer Mode", selection: Binding(get: { session.mode }, set: session.selectMode)) {
        Text("Fujimod").tag(TransferMode.fujimod)
        Text("PC AUTO SAVE").tag(TransferMode.pcAutoSave)
      }.pickerStyle(.segmented)
        .disabled(!session.switching && (!v.enabled || ["Importing", "Connecting", "Choosing photos"].contains(v.status)))
        .listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
    }
    Section {
      ConnectionLink()
      Button(v.primary) { session.connect(v.action) }
        .disabled(!v.enabled || session.switching)
    }
    Section {
      if let failure {
        VStack(alignment: .leading, spacing: 6) {
          Text(failure.message).font(.headline)
          Text("Pair again with a QR code to resume transfers.").foregroundStyle(.secondary)
          if let report = log.history.first(where: { $0.isReport }),
             let count = report.fields["depth"], (1...64).contains(count) {
            Label(count == 1 ? "1 photo queued" : "\(count) photos queued", systemImage: "photo.stack")
              .font(.subheadline.weight(.medium)).padding(.top, 3)
          }
        }.fixedSize(horizontal: false, vertical: true).padding(.vertical, 4)
        DisclosureGroup("How to Pair Again") {
          Text("1. Stop receiving if needed, then tap Forget Camera. Choose Pair with QR Code.")
          Text("2. On the camera, open Companion App Setup → Scan QR Code. Scan the code and choose Pair.")
          Text("3. Tap Save Pairing on this iPhone.")
          Text("Pairing again clears the transfer queue. The photos stay on the SD card.")
            .foregroundStyle(.secondary)
        }.font(.subheadline)
      } else if !v.paired {
        PCImportPanel(destination: session.destination, editable: v.canSetup, progress: v.progress)
      } else {
        TransferDetails(delivery: v.delivery)
      }
      if let issue = v.issue ?? v.delivery.issue { Text(issue).foregroundStyle(.orange) }
    }
    Section {
      if v.canChoose {
        Toggle(
          "Choose Photos",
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
    }
    Section {
      Toggle(
        "Geotag on Import",
        isOn: Binding(get: { v.tracking }, set: { _ in session.connect(.geotag) }))
    }
    Section {
      Toggle("Remote Diagnostics", isOn: $remote)
        .disabled(!Diagnostics.configured)
        .onChange(of: remote) { _, on in
          Diagnostics.shared.configure(on)
          if on { session.reportScreen() }
        }
      Toggle("Save Raw Trace", isOn: $tracing)
        .disabled(!v.canSetup)
        .onChange(of: tracing) { _, enabled in
          if !enabled {
            lastDelivery = 0
            try? FileManager.default.removeItem(
              at: Library.folder.appending(path: "delivery.trace"))
          }
        }
      if tracing {
        if lastDelivery > 0 {
          LabeledContent("Last Photos Save") {
            Text(
              Date(timeIntervalSince1970: lastDelivery), format: .dateTime.hour().minute().second()
            )
            .monospacedDigit()
          }
        }
        let log = Library.folder.appending(path: "delivery.trace")
        if FileManager.default.fileExists(atPath: log.path) {
          ShareLink(item: log) { Label("Share Delivery Trace", systemImage: "square.and.arrow.up") }
        }
      }
    }
    if !v.recovery.isEmpty {
      Section("Interrupted Imports") {
        Button("Check Photos") { session.connect(.check) }
        ForEach(v.recovery, id: \.token) { row in
          Button("Allow Reimport of " + row.filename) { session.connect(.retry(row.token)) }
        }
      }
    }
  }
}

private struct PairCamera: View {
  @EnvironmentObject var session: Session
  @ObservedObject var entry: PairingEntry
  @State private var confirmSpace = false

  private var spaceWarning: String? {
    let leading = entry.password.hasPrefix(" ")
    let trailing = entry.password.hasSuffix(" ")
    if leading && trailing { return "The password starts and ends with a space." }
    if leading { return "The password starts with a space." }
    if trailing { return "The password ends with a space." }
    return nil
  }
  var body: some View {
    Form {
      if let image = entry.image {
        Image(decorative: image, scale: 1).interpolation(.none).resizable().scaledToFit()
        Button("Save Pairing") { session.connect(.savePairing) }
      } else {
        TextField("Hotspot name", text: $entry.name)
          .textInputAutocapitalization(.never).autocorrectionDisabled()
        TextField("Password", text: $entry.password)
          .textInputAutocapitalization(.never).autocorrectionDisabled()
          .keyboardType(.asciiCapable).privacySensitive()
        if let warning = spaceWarning {
          Label(warning, systemImage: "exclamationmark.triangle.fill")
            .font(.subheadline).foregroundStyle(.orange)
        }
        Button("Show QR Code") {
          if spaceWarning != nil { confirmSpace = true }
          else { session.connect(.showCode) }
        }
        .alert("Check Hotspot Password", isPresented: $confirmSpace) {
          Button("Edit Password", role: .cancel) {}
          Button("Use as Entered") { session.connect(.showCode) }
        } message: { Text(spaceWarning ?? "") }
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
