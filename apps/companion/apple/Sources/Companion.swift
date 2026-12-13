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
    }.tint(.yellow)
  }

  @ViewBuilder private func content(_ destination: Destination) -> some View {
    switch destination.tab {
    case .camera: NavigationStack { CameraHome().navigationTitle(destination.title) }
    case .record:
      NavigationStack {
        ContentUnavailableView(
          "Live View", systemImage: "camera.viewfinder",
          description: Text("Remote shooting isn’t available for this connection.")
        )
        .navigationTitle(destination.title)
      }
    case .review: NavigationStack { Review().navigationTitle(destination.title) }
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
    List {
      #if DEBUG
        if session.studio {
          Section { CameraPicker() }
        } else {
          controls(v)
        }
      #else
        controls(v)
      #endif
    }
    .scrollContentBackground(.hidden).background(.black)
    .navigationDestination(
      isPresented: Binding(get: { v.pairing }, set: { if !$0 { session.connect(.cancelPairing) } })
    ) {
      PairCamera(entry: session.entry)
    }
  }

  @ViewBuilder private func controls(_ v: ConnectionScreen) -> some View {
    Section {
      VStack(alignment: .leading, spacing: 8) {
        if let image = v.illustration {
          Image(image).resizable().scaledToFit().frame(maxHeight: 160)
        }
        Text(v.displayName).font(.title2.bold())
        Text(v.status).foregroundStyle(.secondary)
        if v.progress > 0 && v.progress < 1 { ProgressView(value: v.progress) }
      }.padding(.vertical, 8)
      if let issue = v.issue { Text(issue).foregroundStyle(.orange) }
    }
    Section(v.paired ? "FujiMod · Wi-Fi" : "PC AUTO SAVE") {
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
  }
}

private struct CameraSettings: View {
  @EnvironmentObject var session: Session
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
        CameraPicker()
        Section("Custom Settings") {
          Button {
            session.send(.openLibrary)
          } label: {
            Label("Library", systemImage: "books.vertical")
          }
          ForEach(session.view.favorites, id: \.slot) { favorite in
            LabeledContent(favorite.slot, value: favorite.value).foregroundStyle(.secondary)
          }
        }
      }.scrollContentBackground(.hidden).background(.black)
        .navigationTitle("Settings")
        .navigationDestination(for: SettingsRoute.self) { page in
          switch page {
          case .library: Recipes(browser: session.view.settings)
          case .detail: SettingDetail()
          }
        }
    }
  }
}
