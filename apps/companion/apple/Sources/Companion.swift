import SwiftUI

@main
struct Companion: App {
  @StateObject private var session = Session()
  @Environment(\.scenePhase) private var scene
  var body: some Scene {
    WindowGroup {
      Root(session: session).preferredColorScheme(.dark)
        .onAppear { session.start() }
        .onChange(of: scene) { _, phase in
          session.record(
            phase == .active ? "Foreground" : phase == .background ? "Background" : "Inactive")
        }
    }
  }
}

struct Root: View {
  @ObservedObject var session: Session
  @State private var tab = 0
  var body: some View {
    TabView(selection: $tab) {
      Tab("Camera", systemImage: "camera.fill", value: 0) {
        Camera(session: session, tags: session.geotags)
      }
      Tab("Photos", systemImage: "photo.stack.fill", value: 1) { PhotosGrid(session: session) }
      Tab("Settings", systemImage: "gearshape.fill", value: 2) {
        NavigationStack {
          List {
            Section("PC AUTO SAVE") {
              LabeledContent("Destination", value: session.name)
              Button("Register camera") {
                session.listen(register: true)
                tab = 0
              }.disabled(session.busy)
            }
            Section("Requires a FujiMod camera service") {
              Label("Transfer while shooting", systemImage: "camera").foregroundStyle(.tertiary)
              Label("Shooting settings", systemImage: "slider.horizontal.3").foregroundStyle(
                .tertiary)
            }
            Link("FujiMod", destination: URL(string: "https://fujimod.com/")!)
          }.navigationTitle("Camera settings")
        }
      }
      Tab("Recipes", systemImage: "camera.filters", value: 3) {
        NavigationStack {
          List {
            Section("Custom settings") {
              ForEach(1...7, id: \.self) { n in
                LabeledContent("C\(n)", value: "Unavailable").foregroundStyle(.secondary)
              }
            }
          }.navigationTitle("Recipes")
        }
      }
    }.tint(.white)
      #if DEBUG
        .onAppear { tab = UserDefaults.standard.integer(forKey: "ShowTab") }
      #endif
  }
}

private struct Camera: View {
  @ObservedObject var session: Session
  @ObservedObject var tags: Geotags
  @State private var activity = false
  var status: String {
    if session.stopping { return "Stopping…" }
    switch session.status.phase {
    case .registering: return "Waiting for camera"
    case .connecting: return "Connecting"
    case .importing where session.status.total == 0: return "Checking photos"
    case .importing: return "Saving \(session.status.saved) of \(session.status.total)"
    case .complete, .listening: return "Ready to receive"
    case .registered: return "Registered"
    case .idle, .failed: return session.camera == nil ? "Register camera" : "Start receiving"
    }
  }
  var body: some View {
    NavigationStack {
      List {
        Section {
          VStack(spacing: 8) {
            let model = session.camera?.uppercased().contains("X100T") == true ? "X100T" : "X70"
            if let url = Bundle.main.url(forResource: model, withExtension: "png"),
              let body = UIImage(contentsOfFile: url.path)
            {
              Image(uiImage: body).resizable().scaledToFit().frame(maxWidth: 262)
                .accessibilityHidden(true)
            }
            if let camera = session.camera { Text(camera).font(.headline) }
          }.frame(maxWidth: .infinity).listRowBackground(Color.clear)
        }.listSectionSpacing(4)
        Section {
          HStack(spacing: 14) {
            Image(systemName: "wifi").foregroundStyle(session.busy ? Color.green : Color.white)
            VStack(alignment: .leading, spacing: 4) {
              Text(status).font(.headline)
              Text("PC AUTO SAVE · \(session.name)").font(.caption).foregroundStyle(.secondary)
            }
            Spacer()
            Button {
              if session.busy {
                session.stop()
              } else {
                session.listen(register: session.camera == nil)
              }
            } label: {
              Image(systemName: session.busy ? "stop.fill" : "play.fill")
                .frame(width: 26, height: 32)
            }.buttonStyle(.bordered).buttonBorderShape(.circle).disabled(session.stopping)
              .accessibilityLabel(session.busy ? "Stop" : status)
          }.padding(.vertical, 5)
          if session.status.phase == .importing { ProgressView(value: session.status.fraction) }
          Toggle(isOn: Binding(get: { tags.wanted }, set: tags.set)) {
            Label("Geotag photos", systemImage: tags.active ? "location.fill" : "location")
          }.tint(.green)
        } footer: {
          if let issue = session.issue ?? tags.issue {
            Text(issue).foregroundStyle(.orange)
          } else if session.camera == nil || session.status.phase == .registering {
            Text(
              "On the camera, open PC AUTO SAVE SETTING and choose the same Wi-Fi network as this device."
            )
          } else if session.status.phase == .listening && session.history.isEmpty {
            Text("On the camera, open PLAYBACK MENU → PC AUTO SAVE and select \(session.name).")
          }
        }
        if let last = session.history.first {
          Section("Last import") {
            NavigationLink {
              PhotoDetail(receipt: last)
            } label: {
              HStack(spacing: 12) {
                Thumbnail(receipt: last).frame(width: 60, height: 60).clipShape(
                  .rect(cornerRadius: 9))
                VStack(alignment: .leading) {
                  Text(last.item.photo.filename).font(.headline)
                  Text(last.saved, style: .time).font(.subheadline).foregroundStyle(.secondary)
                }
                Spacer()
                if last.tagged { Image(systemName: "location.fill").foregroundStyle(.secondary) }
              }
            }
          }
        }
      }
      .scrollContentBackground(.hidden).background(.black)
      .navigationTitle("Camera")
      .toolbar {
        Button("Session activity", systemImage: "waveform.path.ecg") { activity = true }
      }.sheet(isPresented: $activity) {
        NavigationStack {
          List(session.log.indices.reversed(), id: \.self) { index in
            Text(session.log[index]).font(.caption.monospaced())
          }
          .navigationTitle("Session activity").navigationBarTitleDisplayMode(.inline)
          .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Done") { activity = false } }
            ToolbarItem { ShareLink(item: session.log.joined(separator: "\n")) }
          }
        }
      }
    }
  }
}

private struct Thumbnail: View {
  let receipt: Receipt
  @State private var image: UIImage?
  var body: some View {
    Color(white: 0.1).aspectRatio(1, contentMode: .fit)
      .overlay {
        if let image {
          Image(uiImage: image).resizable().scaledToFill()
        } else {
          Image(systemName: "photo").foregroundStyle(.secondary)
        }
      }.clipped().contentShape(Rectangle())
      .task(id: receipt.id) { image = UIImage(contentsOfFile: Library.thumbnail(receipt.id).path) }
  }
}

private struct PhotosGrid: View {
  @ObservedObject var session: Session
  var body: some View {
    NavigationStack {
      ScrollView {
        LazyVGrid(
          columns: Array(repeating: GridItem(.flexible(), spacing: 2), count: 3), spacing: 2
        ) {
          ForEach(session.history) { receipt in
            NavigationLink {
              PhotoDetail(receipt: receipt)
            } label: {
              Thumbnail(receipt: receipt).overlay(alignment: .bottomTrailing) {
                if receipt.tagged {
                  Image(systemName: "location.fill").font(.caption).shadow(radius: 3).padding(7)
                }
              }
            }
          }
        }
      }.overlay {
        if session.history.isEmpty {
          ContentUnavailableView("No imports", systemImage: "photo.stack")
        }
      }.navigationTitle("Photos")
    }
  }
}

private struct PhotoDetail: View {
  let receipt: Receipt
  var body: some View {
    ScrollView {
      if let image = UIImage(contentsOfFile: Library.thumbnail(receipt.id).path) {
        Image(uiImage: image).resizable().scaledToFit()
      }
      VStack(spacing: 15) {
        LabeledContent("Camera", value: receipt.item.camera)
        if let date = receipt.item.photo.time {
          LabeledContent("Captured", value: date.formatted())
        }
        LabeledContent("Saved", value: receipt.saved.formatted())
        LabeledContent("Geotag", value: receipt.tagged ? "Added" : "None")
        LabeledContent(
          "Size",
          value: ByteCountFormatter.string(
            fromByteCount: Int64(receipt.item.photo.size), countStyle: .file))
      }.padding()
    }.navigationTitle(receipt.item.photo.filename).navigationBarTitleDisplayMode(.inline)
  }
}
