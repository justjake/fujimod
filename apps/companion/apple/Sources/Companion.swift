import SwiftUI

@main
struct Companion: App {
  @StateObject private var session = Session()
  @Environment(\.scenePhase) private var scene

  var body: some Scene {
    #if os(macOS)
      Window("FujiMod", id: "companion") {
        content.frame(minWidth: 720, minHeight: 560)
      }
      .defaultSize(width: 1060, height: 760)
    #else
      WindowGroup { content }
    #endif
  }
  private var content: some View {
    Root(session: session).preferredColorScheme(.dark)
      .onAppear { session.start() }
      .onChange(of: scene) { _, phase in
        if phase == .active { session.reportPhotoAccess() }
        session.record(
          phase == .active ? "Foreground" : phase == .background ? "Background" : "Inactive")
      }
  }
}

func symbol(_ role: String) -> String {
  switch role {
  case "info": "info.circle"
  case "infoFilled": "info.circle.fill"
  case "activity": "waveform.path.ecg"
  case "add": "plus"
  case "camera": "camera.fill"
  case "photos": "photo.stack.fill"
  case "settings": "gearshape.fill"
  case "recipes": "camera.filters"
  case "transfer": "arrow.down.circle"
  case "location": "location"
  case "tracking": "location.fill"
  case "adjust": "slider.horizontal.3"
  case "external": "arrow.up.right"
  case "previous": "chevron.left"
  case "next": "chevron.right"
  case "download": "square.and.arrow.down"
  case "select": "checkmark.circle"
  case "dismiss": "xmark"
  case "save": "checkmark"
  case "remove": "trash"
  case "expand": "arrow.up.left.and.arrow.down.right"
  case "play": "play.fill"
  case "stop": "stop.fill"
  default: "circle"
  }
}

struct CommandButton: View {
  @EnvironmentObject var session: Session
  let control: Control
  init(_ control: Control) { self.control = control }
  var body: some View {
    Button(control.title, systemImage: symbol(control.icon)) { session.invoke(control.action) }
      .disabled(!control.enabled).opacity(control.enabled ? 1 : 0.42)
  }
}

struct Root: View {
  @Namespace private var zoom
  @ObservedObject var session: Session
  private var view: AppView { session.view }
  private var selection: Binding<Screen> {
    Binding(get: { view.tab }, set: { session.send(.navigate(tab: $0)) })
  }

  var body: some View {
    layout.environmentObject(session)
  }
  @ViewBuilder private var layout: some View {
    #if os(macOS)
      NavigationSplitView {
        List(selection: selection) {
          ForEach(view.destinations) { d in
            Label(d.title, systemImage: symbol(d.icon)).tag(d.id)
          }
        }.navigationSplitViewColumnWidth(min: 168, ideal: 190)
      } detail: {
        if let screen = view.destinations.first(where: { $0.id == view.tab }) {
          destination(screen).id(view.tab)
        }
      }
    #else
      TabView(selection: selection) {
        ForEach(view.destinations) { d in
          Tab(d.title, systemImage: symbol(d.icon), value: d.id) {
            destination(d)
          }
        }
      }.tabViewStyle(.sidebarAdaptable).tint(.white)
    #endif
  }

  private func destination(_ screen: Destination) -> some View {
    NavigationStack {
      Group {
        switch screen.id {
        case .camera: Camera(zoom: zoom)
        case .photos: PhotosGrid(zoom: zoom)
        case .settings: CameraSettings()
        case .recipes: Recipes()
        }
      }.navigationTitle(screen.heading).navigationDestination(
        isPresented: Binding(
          get: { view.tab == screen.id && view.detail != nil },
          set: {
            if !$0, view.tab == screen.id, let detail = view.detail { session.invoke(detail.close) }
          })
      ) {
        if let detail = view.detail, let receipt = view.history.first(where: { $0.id == detail.id })
        {
          PhotoDetail(receipt: receipt, detail: detail, assets: session.assets)
            #if os(iOS)
              .navigationTransition(.zoom(sourceID: screen.id.rawValue + "-" + detail.id, in: zoom))
            #endif
        }
      }
    }
  }
}

private struct Camera: View {
  let zoom: Namespace.ID
  @EnvironmentObject private var session: Session
  private var view: AppView { session.view }
  var body: some View {
    GeometryReader { size in
      ScrollView {
        VStack(spacing: 22) {
          VStack(spacing: 12) {
            if let url = Bundle.main.url(forResource: view.illustration, withExtension: "png"),
              let art = PlatformImage(contentsOfFile: url.path)
            {
              Image(platform: art).resizable().scaledToFit()
                .frame(maxWidth: size.size.width > 600 ? 390 : 302, maxHeight: 230)
                .accessibilityHidden(true)
            }
            if let camera = view.camera {
              Text(camera).font(.title2.weight(.semibold)).multilineTextAlignment(.center)
            }
          }.padding(.vertical, 16).frame(maxWidth: .infinity)
          VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 0) {
              Button {
                session.invoke(view.primary.action)
              } label: {
                HStack(spacing: 14) {
                  Image(systemName: "wifi").font(.title3).frame(width: 26)
                  VStack(alignment: .leading, spacing: 4) {
                    Text(view.status).font(.headline)
                    Text(view.connection).font(.caption).foregroundStyle(
                      .secondary)
                  }
                  Spacer()
                  Image(systemName: symbol(view.primary.icon))
                    .font(.subheadline.bold()).frame(width: 36, height: 36)
                    .background(.white.opacity(0.1), in: Circle())
                }.contentShape(Rectangle())
              }.buttonStyle(.plain).disabled(!view.primary.enabled)
                .accessibilityLabel(view.primary.title).padding(.vertical, 16)
              if let progress = view.progress { ProgressView(value: progress).padding(.bottom, 12) }
              Divider().padding(.leading, 40)
              Toggle(
                isOn: Binding(
                  get: { view.geotag.checked == true },
                  set: { _ in session.invoke(view.geotag.action) })
              ) {
                HStack(spacing: 14) {
                  Image(systemName: symbol(view.geotag.icon)).frame(width: 26)
                  Text(view.geotag.title)
                  Spacer()
                }
              }.toggleStyle(.switch).tint(.green).padding(.vertical, 13)
            }.padding(.horizontal, 18).panel()
            if let issue = view.issue {
              Text(issue).font(.footnote).foregroundStyle(.orange).padding(.horizontal, 12)
            } else if let hint = view.hint {
              Text(hint).font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 12)
            }
          }
          if let last = view.history.first {
            VStack(alignment: .leading, spacing: 12) {
              Text(view.lastImport).font(.title3.bold())
              Button {
                session.invoke(view.open, id: last.id)
              } label: {
                HStack(spacing: 14) {
                  Thumbnail(url: Library.thumbnail(last.id), pixels: 256).frame(
                    width: 74, height: 74
                  )
                  .clipShape(.rect(cornerRadius: 12))
                  #if os(iOS)
                    .matchedTransitionSource(id: "camera-" + last.id, in: zoom)
                  #endif
                  VStack(alignment: .leading, spacing: 5) {
                    Text(last.item.photo.filename).font(.headline)
                    Text(last.saved, format: .dateTime.month().day().hour().minute()).font(
                      .subheadline
                    ).foregroundStyle(.secondary)
                  }
                  Spacer()
                  if last.tagged { Image(systemName: "location.fill").foregroundStyle(.secondary) }
                  Image(systemName: "chevron.right").font(.caption.bold()).foregroundStyle(
                    .tertiary)
                }.padding(12).panel().contentShape(Rectangle())
              }.buttonStyle(.plain)
            }
          }
        }.frame(maxWidth: 540).padding(.horizontal, 20).padding(.bottom, 24).frame(
          maxWidth: .infinity, minHeight: size.size.width > 600 ? size.size.height * 0.91 : 0)
      }
    }.background(.black)
      .toolbar {
        CommandButton(view.activityButton)
      }.navigationDestination(
        isPresented: Binding(
          get: { view.activity }, set: { if !$0 { session.invoke(view.dismiss) } })
      ) {
        List(view.log.indices, id: \.self) { index in
          Text(view.log[index]).font(.footnote.monospaced()).textSelection(.enabled)
        }.navigationTitle(view.activityButton.title)
          .toolbar { ShareLink(item: view.log.joined(separator: "\n")) }
      }
  }
}

extension View {
  func panel() -> some View {
    background(Color(white: 0.105), in: RoundedRectangle(cornerRadius: 22, style: .continuous))
  }
}

private struct CameraSettings: View {
  @EnvironmentObject private var session: Session
  var body: some View {
    List {
      ForEach(session.view.settings) { group in
        Section(group.title) {
          if let value = group.value {
            LabeledContent(value[0], value: value[1])
          }
          ForEach(group.controls) { control in CommandButton(control) }
        }
      }
    }.scrollContentBackground(.hidden).background(.black)
  }
}

private struct Recipes: View {
  @EnvironmentObject private var session: Session
  var body: some View {
    List {
      if !session.view.slots.isEmpty {
        Section(session.view.favorites) {
          ForEach(session.view.slots, id: \.self) { slot in
            LabeledContent(slot, value: session.view.unavailable)
          }
        }
      }
    }.overlay {
      if session.view.slots.isEmpty {
        ContentUnavailableView(session.view.noRecipes, systemImage: "camera.filters")
      }
    }.scrollContentBackground(.hidden).background(.black)
  }
}
