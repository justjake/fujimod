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
  case "qr": "qrcode"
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
  let id: String?
  init(_ control: Control, id: String? = nil) {
    self.control = control
    self.id = id
  }
  var body: some View {
    Button(control.title, systemImage: symbol(control.icon)) {
      session.invoke(control.action, id: id)
    }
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
        case .recipes: if let browser = view.recipes { Recipes(browser: browser) }
        }
      }.navigationTitle(screen.heading)
        .navigationDestination(
          isPresented: Binding(
            get: { screen.id == .camera && view.setup != nil },
            set: { if !$0, let setup = view.setup { session.invoke(setup.cancel.action) } }
          )
        ) {
          if let setup = view.setup {
            PairCamera(entry: session.entry, form: setup)
          }
        }
        .navigationDestination(
          isPresented: Binding(
            get: { view.tab == screen.id && view.detail != nil },
            set: {
              if !$0, view.tab == screen.id, let detail = view.detail {
                session.invoke(detail.close)
              }
            })
        ) {
          if let detail = view.detail,
            let receipt = view.history.first(where: { $0.id == detail.id })
          {
            PhotoDetail(receipt: receipt, detail: detail, assets: session.assets)
              #if os(iOS)
                .navigationTransition(
                  .zoom(sourceID: screen.id.rawValue + "-" + detail.id, in: zoom))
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
  @Environment(\.dynamicTypeSize) private var typeSize

  var body: some View {
    GeometryReader { proxy in
      let width = proxy.size.width
      let wide = width >= 800 && !typeSize.isAccessibilitySize
      ScrollView {
        Group {
          if wide, view.camera != nil {
            HStack(alignment: .top, spacing: 42) {
              controls(compact: false).frame(width: min(350, width * 0.36))
              latestImport.frame(maxWidth: .infinity)
            }.frame(maxWidth: 1320)
          } else {
            VStack(spacing: 24) {
              controls(compact: view.camera != nil)
              latestImport
            }.frame(maxWidth: 600)
          }
        }
        .padding(.horizontal, wide ? 32 : 20)
        .padding(.top, wide ? 24 : 10).padding(.bottom, 24)
        .frame(maxWidth: .infinity)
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

  @ViewBuilder private var illustration: some View {
    if let model = view.illustration,
      let url = Bundle.main.url(forResource: model, withExtension: "png"),
      let art = PlatformImage(contentsOfFile: url.path)
    {
      Image(platform: art).resizable().scaledToFit().accessibilityHidden(true)
    }
  }

  @ViewBuilder private var latestImport: some View {
    if let latest = view.recent.first,
      let receipt = view.history.first(where: { $0.id == latest })
    {
      imports(receipt)
    } else if view.camera != nil {
      ContentUnavailableView(view.noImports, systemImage: "photo.stack")
        .frame(maxWidth: .infinity).aspectRatio(1.5, contentMode: .fit)
    }
  }

  private func receiverRow<Trailing: View>(@ViewBuilder trailing: () -> Trailing) -> some View {
    HStack(spacing: 14) {
      Image(systemName: "wifi").font(.title3).frame(width: 26).accessibilityHidden(true)
      VStack(alignment: .leading, spacing: 4) {
        Text(view.status).font(.headline).monospacedDigit()
        Text(view.connection).font(.caption).foregroundStyle(.secondary)
      }.accessibilityElement(children: .combine).accessibilityIdentifier("receiverStatus")
      Spacer(minLength: 0)
      trailing()
    }.padding(.vertical, 9).frame(minHeight: 66).contentShape(Rectangle())
  }

  @ViewBuilder private var receiverButton: some View {
    let action = CommandButton(view.primary).labelStyle(.iconOnly)
      .accessibilityIdentifier("receiverAction")
    #if compiler(>=6.2)
      if #available(iOS 26, macOS 26, *) {
        action.buttonStyle(.glass).buttonBorderShape(.circle).controlSize(.large)
      } else {
        action.buttonStyle(.bordered).buttonBorderShape(.circle).controlSize(.large)
      }
    #else
      action.buttonStyle(.bordered).buttonBorderShape(.circle).controlSize(.large)
    #endif
  }

  private func controls(compact: Bool) -> some View {
    VStack(spacing: compact ? 18 : 24) {
      if compact, let name = view.camera, !typeSize.isAccessibilitySize {
        HStack(spacing: 17) {
          if view.illustration != nil { illustration.frame(width: 90, height: 56) }
          Text(name).font(.title3.weight(.semibold))
          Spacer(minLength: 0)
        }.frame(minHeight: 56)
      } else if view.camera != nil {
        VStack(spacing: 12) {
          if view.illustration != nil { illustration.frame(maxWidth: 300, maxHeight: 200) }
          if let camera = view.camera {
            Text(camera).font(.title2.weight(.semibold)).multilineTextAlignment(.center)
          }
        }.padding(.vertical, 12).frame(maxWidth: .infinity)
      }
      VStack(alignment: .leading, spacing: 10) {
        VStack(alignment: .leading, spacing: 0) {
          if view.primaryRow {
            Button {
              session.invoke(view.primary.action)
            } label: {
              receiverRow {
                Image(systemName: symbol(view.primary.icon))
                  .font(.title3.weight(.medium)).frame(width: 48, height: 48)
                  .background(.white.opacity(0.1), in: Circle())
              }
            }.buttonStyle(.plain).disabled(!view.primary.enabled)
              .accessibilityLabel(view.primary.title).accessibilityIdentifier("receiverAction")
          } else {
            receiverRow { receiverButton }
          }
          Divider().padding(.leading, 40).overlay(alignment: .leading) {
            if let progress = view.progress {
              ProgressView(value: progress).padding(.leading, 40)
            }
          }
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
          }.toggleStyle(.switch).tint(.green).disabled(!view.geotag.enabled).padding(.vertical, 13)
        }.padding(.horizontal, 18).panel()
        ForEach(view.recovery) { item in
          VStack(alignment: .leading, spacing: 10) {
            Label(item.title, systemImage: "exclamationmark.triangle")
              .font(.headline).foregroundStyle(.orange)
            Text(item.message).font(.subheadline).foregroundStyle(.secondary)
            ViewThatFits(in: .horizontal) {
              HStack { recoveryActions(item) }.fixedSize()
              VStack(alignment: .leading) { recoveryActions(item) }
            }.buttonStyle(.bordered).labelStyle(.titleOnly)
          }.frame(maxWidth: .infinity, alignment: .leading).padding(18).panel()
        }
        if let alternate = view.alternative {
          CommandButton(alternate).frame(maxWidth: .infinity).padding(.vertical, 12)
        }
        if let issue = view.issue {
          Text(issue).font(.footnote).foregroundStyle(.orange).padding(.horizontal, 12)
        } else if let hint = view.hint {
          Text(hint).font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 12)
        }
      }
    }
  }

  @ViewBuilder private func recoveryActions(_ item: AppView.Recovery) -> some View {
    if let check = item.check { CommandButton(check, id: item.id) }
    CommandButton(item.retry, id: item.id)
  }

  private func imports(_ latest: Receipt) -> some View {
    VStack(alignment: .leading, spacing: 10) {
      HStack(alignment: .firstTextBaseline) {
        Text(view.lastImport).font(.title3.bold())
        Spacer()
        Button {
          session.invoke(view.showImports.action)
        } label: {
          HStack(spacing: 5) {
            Text(view.showImports.title)
            Image(systemName: symbol(view.showImports.icon)).font(.caption.weight(.semibold))
          }.font(.subheadline).foregroundStyle(.secondary)
        }.buttonStyle(.plain).disabled(!view.showImports.enabled)
      }
      Button {
        session.invoke(view.open, id: latest.id)
      } label: {
        VStack(spacing: 10) {
          Thumbnail(url: Library.thumbnail(latest.id), pixels: 1200, fit: true)
            .aspectRatio(1.5, contentMode: .fit)
            .clipShape(.rect(cornerRadius: 12))
            #if os(iOS)
              .matchedTransitionSource(id: "camera-" + latest.id, in: zoom)
            #endif
          HStack(spacing: 6) {
            Text(latest.item.photo.filename).fontWeight(.medium)
            if latest.tagged { Image(systemName: "location.fill") }
            Spacer()
            Text(latest.saved, format: .dateTime.month().day().hour().minute()).monospacedDigit()
          }.font(.footnote).foregroundStyle(.secondary)
        }.contentShape(Rectangle())
      }.buttonStyle(.plain).accessibilityIdentifier("latestImport")
      if view.recent.count > 1 {
        LazyVGrid(
          columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 5), spacing: 5
        ) {
          ForEach(view.recent.dropFirst(), id: \.self) { id in
            if let item = view.history.first(where: { $0.id == id }) {
              Button {
                session.invoke(view.open, id: id)
              } label: {
                Thumbnail(url: Library.thumbnail(id), pixels: 300)
                  .aspectRatio(1.18, contentMode: .fit)
                  .clipShape(.rect(cornerRadius: 6))
                  #if os(iOS)
                    .matchedTransitionSource(id: "camera-" + id, in: zoom)
                  #endif
              }.buttonStyle(.plain).accessibilityLabel(item.item.photo.filename)
            }
          }
        }.padding(.top, 2)
      }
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
