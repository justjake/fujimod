#if os(iOS)
import AVKit
import CompanionTypes
import SwiftUI

struct SyncIntroduction: View {
  @EnvironmentObject private var session: Session
  let begin: () -> Void

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 20) {
        HStack(spacing: 16) {
          CameraArtwork(asset: session.view.connection.illustration)
            .frame(width: 130, height: 84)
          Image(systemName: "personalhotspot").font(.title).foregroundStyle(.green)
          Image(systemName: "iphone").font(.system(size: 68, weight: .light))
        }.frame(maxWidth: .infinity).accessibilityHidden(true)
        Text("Shoot to iPhone")
          .font(.largeTitle.bold())
        Text("With Fujimod installed on your camera, Fujimod Sync saves each new shot to Photos on this iPhone.")
        instruction("personalhotspot", "Your iPhone is the hotspot",
          "Your camera joins your iPhone’s Personal Hotspot over Wi-Fi, even away from home.")
        instruction("qrcode.viewfinder", "Pair once",
          "Enter your hotspot name and password here, then scan the QR code with your camera.")
        instruction("bolt.fill", "Connect for each shoot",
          "Turn on Personal Hotspot yourself or have Shortcuts do it when you open Fujimod.")
      }
      .frame(maxWidth: 510, alignment: .leading)
      .padding(24)
    }
    .navigationTitle("Fujimod Sync").navigationBarTitleDisplayMode(.inline)
    .safeAreaInset(edge: .bottom) {
      Button(action: begin) { Text("Pair Camera").bold().frame(maxWidth: .infinity) }
        .buttonStyle(.borderedProminent).controlSize(.large)
        .padding().background(.bar)
    }
  }

  private func instruction(_ symbol: String, _ title: String, _ detail: String) -> some View {
    HStack(alignment: .top, spacing: 14) {
      Image(systemName: symbol).font(.title2).foregroundStyle(.tint)
        .frame(width: 30).accessibilityHidden(true)
      VStack(alignment: .leading, spacing: 4) {
        Text(title).font(.headline)
        Text(detail).foregroundStyle(.secondary)
      }
    }
  }
}

struct HotspotSetup: View {
  @EnvironmentObject private var session: Session
  @Environment(SettingsShortcuts.self) private var shortcuts
  @Environment(\.dismiss) private var dismiss
  private var connection: ConnectionScreen { session.view.connection }

  var body: some View {
    Form {
      Section {
        LabeledContent("Receiver", value: connection.headline)
        if connection.action == .start {
          Button("Resume Listening") { session.connect(.start) }.disabled(!connection.enabled)
        }
        if let issue = connection.issue { Text(issue).foregroundStyle(.orange) }
      }
      Section {
        if connection.geo.tracking {
          Label("Geolocation On", systemImage: "location.fill")
        } else {
          Button { session.connect(.geotag(.record)) } label: {
            Label("Enable Geotagging", systemImage: "location")
          }
        }
        if let status = connection.geo.status { Text(status).foregroundStyle(.secondary) }
      } header: {
        Text("Before you open Settings")
      } footer: {
        if connection.geo.tracking {
          Text("Location updates help Fujimod keep listening while you’re in Settings.")
        } else {
          Text("Record and Tag Later saves locations for your photos and helps Fujimod keep listening in Settings. Allow location access when prompted.")
        }
      }
      Section {
        NavigationLink {
          HotspotAutomation()
        } label: {
          Label("When Fujimod Opens", systemImage: "bolt.fill")
        }
      } header: {
        Text("Automatic")
      } footer: {
        Text("Let Shortcuts turn on Personal Hotspot each time you open Fujimod.")
      }
      Section {
        Text("Once Fujimod is listening, open Settings → Personal Hotspot. Turn on Allow Others to Join. For X70, turn on Maximize Compatibility if available.")
        Text("Stay on that screen until you see Personal Hotspot activity indicating the camera joined. Then return to Fujimod.")
        Button { Task { await shortcuts.request(.hotspot) } } label: {
          Label("Open Personal Hotspot Settings", systemImage: "personalhotspot")
        }
      } header: {
        Text("Manual")
      }
    }
    .navigationTitle("Hotspot Setup").navigationBarTitleDisplayMode(.inline)
    .toolbar { Button("Done") { dismiss() } }
  }
}

private struct HotspotAutomation: View {
  @Environment(\.scenePhase) private var phase
  @Environment(SettingsShortcuts.self) private var shortcuts
  @State private var showingGuide = false
  @State private var preview: AVPlayer?

  private func addShortcut() {
    Task { await shortcuts.add(.enable) }
  }

  var body: some View {
    Form {
      Section {
        Label("When Fujimod opens", systemImage: "app.badge")
        Label("Turn Personal Hotspot on", systemImage: "personalhotspot")
      } footer: {
        Text("This also runs when you switch back to Fujimod. Leaving the app keeps the hotspot on.")
      }
      Section("In Shortcuts") {
        Text("1. Add Fujimod iPhone if it isn’t already installed.")
        Text("2. Create an App automation for Fujimod, choose Is Opened and Run Immediately.")
        Text("3. Add a Text action containing enable, then Run Shortcut → Fujimod iPhone with that text as input.")
        Text("4. Save, then switch back to Fujimod to try it.")
      } footer: {
        Text("Reuse the same Fujimod iPhone shortcut for Settings, recovery and this automation.")
      }
      Section {
        if showingGuide {
          HotspotGuide(onStart: addShortcut, onStop: { showingGuide = false })
            .aspectRatio(16 / 9, contentMode: .fit)
            .listRowInsets(EdgeInsets())
        } else if HotspotGuide.available {
          Button { showingGuide = true } label: {
            Label("Add with Video Guide", systemImage: "pip.enter")
          }
        } else if let movie = HotspotGuide.movie {
          Button { preview = AVPlayer(url: movie) } label: {
            Label("Watch Video Guide", systemImage: "play.rectangle")
          }
        }
        Button("Add Shortcut", action: addShortcut).disabled(showingGuide)
      }
    }
    .sheet(isPresented: Binding(get: { preview != nil }, set: { if !$0 { preview = nil } })) {
      NavigationStack {
        VideoPlayer(player: preview)
          .accessibilityIdentifier("HotspotGuidePlayer")
          .onAppear { preview?.play() }
          .navigationTitle("Video Guide").navigationBarTitleDisplayMode(.inline)
          .toolbar { Button("Done") { preview = nil } }
      }
      .presentationDetents([.medium])
    }
    .onChange(of: shortcuts.prompt) { _, prompt in
      if prompt != nil { showingGuide = false }
    }
    .onChange(of: phase) { _, phase in
      if phase == .active { showingGuide = false }
    }
    .navigationTitle("When Fujimod Opens").navigationBarTitleDisplayMode(.inline)
  }
}
#endif
