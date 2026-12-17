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
  @StateObject private var network = CameraNetwork()
  @Environment(\.scenePhase) private var scenePhase
  @EnvironmentObject var session: Session
  var body: some View {
    TabView(selection: Binding(get: { session.view.tab }, set: { session.send(.navigate($0)) })) {
      ForEach(session.view.destinations, id: \.tab) { destination in
        content(destination).tabItem {
          Label(destination.title, systemImage: destination.symbol)
        }.tag(destination.tab)
      }
    }.reviewAccessory(session)
      .cameraRegistration(session)
      .onChange(of: scenePhase, initial: true) {
        if scenePhase == .active { network.start() } else { network.stop() }
      }
      .onChange(of: session.view.connection.camera) { network.reset() }
      .task(id: scenePhase) {
        guard scenePhase == .active else { return }
        while !Task.isCancelled {
          network.refresh()
          try? await Task.sleep(for: .seconds(4))
        }
      }
      .task(id: network.wifi) {
        guard network.wifi != nil else { return }
        while !Task.isCancelled {
          let view = session.view
          await network.discover(available: scenePhase == .active && view.preview == nil
            && view.connection.canReconfigure && !view.connection.reviewing)
          try? await Task.sleep(for: .seconds(4))
        }
      }
      .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
        TransferStatus.shared.foreground()
      }
      .onOpenURL { url in
        switch url {
        case DeliveryActivity.cameraURL:
          session.send(.navigate(.camera))
        case DeliveryActivity.hotspotURL:
          NetworkSettings.hotspot.open()
        default:
          break
        }
      }
  }

  @ViewBuilder private func content(_ destination: Destination) -> some View {
    switch destination.tab {
    case .camera:
      NavigationStack {
        if let camera = session.view.preview {
          Dashboard(camera: camera)
        } else {
          CameraHome(network: network).navigationTitle(destination.title)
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
  #if DEBUG && targetEnvironment(simulator)
  @State private var reviewHistory = UserDefaults.standard.bool(forKey: "ShowHistory")
  #endif
  @State private var forgetting: ReceiverCamera?
  @ObservedObject var network: CameraNetwork
  @State private var pickingBody = false
  @State private var editingName = false
  @State private var nickname = ""
  @AppStorage("RemoteDiagnostics") private var remote = Diagnostics.configured
  @AppStorage("PCImportAutomatically") private var automaticImport = false
  @AppStorage("TraceDelivery") private var tracing = false
  @AppStorage("LastDelivery") private var lastDelivery = 0.0
  @EnvironmentObject var session: Session
  var body: some View {
    let v = session.view.connection
    List { controls(v) }
      .listSectionSpacing(16)
      .sheet(isPresented: $pickingBody, onDismiss: { session.connect(.searchBodies(nil)) }) {
        CameraBodyPicker()
      }
      .confirmationDialog(
        forgetting.map { "Forget " + $0.name + " in " + ($0.sync ? "Fujimod Sync" : "PC Auto Save") + "?" } ?? "",
        isPresented: Binding(get: { forgetting != nil }, set: { if !$0 { forgetting = nil } }),
        titleVisibility: .visible, presenting: forgetting
      ) { camera in
        Button("Forget", role: .destructive) { session.connect(.forget(camera.id)) }
        Button("Cancel", role: .cancel) {}
      }
      .scrollDismissesKeyboard(.immediately)
      .toolbar {
        ToolbarItem(placement: .topBarLeading) { ReceiverPicker() }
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

  private func forget(_ camera: ReceiverCamera, in view: ConnectionScreen) -> some View {
    Button("Forget", role: .destructive) { forgetting = camera }
      .disabled(!view.canReconfigure)
  }

  @ViewBuilder private func controls(_ v: ConnectionScreen) -> some View {
    let selected = v.cameras.first { $0.id == v.camera }
    let sync = selected?.sync
    let playback = selected?.playback
    let failure = sync == nil ? nil : log.pairingFailure
    Section {
      VStack(spacing: 6) {
        Button {
          session.connect(.searchBodies(""))
          pickingBody = true
        } label: {
          CameraArtwork(asset: v.illustration)
            .frame(width: 204, height: 112)
            .shadow(color: .black.opacity(0.16), radius: 8, y: 5)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Choose Camera Body")
        .accessibilityValue(v.illustration ?? "Automatic")
        .padding(.bottom, 4)
        HStack(spacing: 8) {
          Text(v.displayName).font(.title2.bold()).accessibilityAddTraits(.isHeader)
          if let selected {
            Button {
              nickname = selected.name
              editingName = true
            } label: {
              Image(systemName: "pencil").frame(width: 32, height: 32)
            }
            .buttonStyle(.borderless).accessibilityLabel("Edit Camera Name")
            .alert("Camera Name", isPresented: $editingName) {
              TextField("Name", text: $nickname).autocorrectionDisabled()
              Button("Save") { session.renameCamera(selected.id, to: nickname) }
              Button("Use Default Name") { session.renameCamera(selected.id, to: "") }
              Button("Cancel", role: .cancel) {}
            }
          }
        }
        HStack(spacing: 8) {
          if failure != nil && v.showingPaired {
            Label("Pairing Failed", systemImage: "exclamationmark.triangle.fill")
              .foregroundStyle(.orange)
          } else {
            Text(v.headline).foregroundStyle(.secondary)
          }
          Text("·").foregroundStyle(.tertiary).accessibilityHidden(true)
          Button(v.primary) { session.connect(v.action) }
            .buttonStyle(.borderless).disabled(!v.enabled)
        }.font(.subheadline)
      }
      .multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.vertical, 4)
      .listRowBackground(Color.clear)
    }
    if let offer = v.pendingOffer {
      Section {
        Button { session.send(.navigate(.review)) } label: {
          Label("Review Photos", systemImage: "photo.on.rectangle")
        }
        Button { session.connect(.browse(.importAll(offer: offer))) } label: {
          Label("Import All New", systemImage: "square.and.arrow.down")
        }
      }
    }
    GeolocationSection(geo: v.geo, send: session.connect)
    WiFiSection(network: network)
    Section {
      if let pair = v.setup.first(where: { $0.event == .pair }) {
        Button { session.connect(pair.event) } label: {
          Label(pair.title, systemImage: "qrcode")
        }.disabled(!pair.enabled)
      }
      if let failure {
        VStack(alignment: .leading, spacing: 6) {
          Text(failure.message).font(.headline)
          Text("Pair again with a QR code to resume transfers.").foregroundStyle(.secondary)
          if let report = log.row(log.screen.reportIndex),
             let count = report.fields["depth"], (1...64).contains(count) {
            Label(count == 1 ? "1 photo queued" : "\(count) photos queued", systemImage: "photo.stack")
              .font(.subheadline.weight(.medium)).padding(.top, 3)
          }
        }.fixedSize(horizontal: false, vertical: true).padding(.vertical, 4)
        DisclosureGroup("How to Pair Again") {
          Text("1. Tap Forget in Fujimod Sync, then Show Pairing QR Code.")
          Text("2. On the camera, open Companion App Setup → Scan QR Code. Scan the code and choose Pair.")
          Text("3. Tap Save Pairing on this iPhone.")
          Text("Pairing again clears the transfer queue. The photos stay on the SD card.")
            .foregroundStyle(.secondary)
        }.font(.subheadline)
      }
      TransferDetails(camera: sync)
      if let sync { forget(sync, in: v) }
    } header: {
      Text("Fujimod Sync").font(.headline).foregroundStyle(.primary).textCase(nil)
    } footer: {
      Text("Continuously sync photos as you shoot. Works with Personal Hotspot. Requires custom firmware.")
    }
    Section {
      Toggle("Automatically Import New Photos", isOn: $automaticImport)
        .disabled(!v.canReconfigure)
        .onChange(of: automaticImport) { _, enabled in session.connect(.confirmImports(!enabled)) }
      PCImportPanel(destination: session.destination, camera: playback)
      TransferDetails(camera: playback)
      if let playback { forget(playback, in: v) }
    } header: {
      Text("PC Auto Save").font(.headline).foregroundStyle(.primary).textCase(nil)
    } footer: {
      Text("Start PC Auto Save from the camera’s playback menu.")
    }
    CameraRemoteSection(network: network, profile: v.camera).id(v.camera)
    Section {
      if let issue = v.issue { Text(issue).foregroundStyle(.orange) }
      ConnectionLink()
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
        if session.view.connection.paired {
          Button("Edit Hotspot") {
            entry.clear()
            entry.restoreHotspot()
          }
        }
        Button(session.view.connection.paired ? "Done" : "Save Pairing") { session.connect(.savePairing) }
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
      .onAppear {
        entry.restoreHotspot()
        if session.view.connection.paired && !entry.name.isEmpty && !entry.password.isEmpty
            && spaceWarning == nil {
          session.connect(.showCode)
        }
      }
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
