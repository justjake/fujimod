import CompanionTypes
import SwiftUI

private struct CameraToolbar: ToolbarContent {
  var body: some ToolbarContent {
    #if os(iOS)
      ToolbarItem(placement: .topBarLeading) { CameraPicker() }
    #else
      ToolbarItem(placement: .navigation) { CameraPicker() }
    #endif
  }
}

private struct Incoming: View {
  @EnvironmentObject var session: Session
  let camera: CameraPreview
  var body: some View {
    VStack(spacing: 10) {
      HStack {
        Circle().fill(camera.connected ? Color.green : Color.secondary).frame(width: 8, height: 8)
        Text(camera.status).font(.subheadline.weight(.medium)).monospacedDigit()
        Spacer()
        if let action = camera.transferAction {
          Button(action) { session.send(.photo(camera: camera.name, input: .pause)) }
            .buttonStyle(.borderless).accessibilityIdentifier("transfer")
        }
        if let battery = camera.battery {
          Label(
            "\(battery)%", systemImage: battery > 70 ? "battery.75percent" : "battery.50percent"
          )
          .font(.subheadline).monospacedDigit()
        }
      }.frame(minHeight: 40)
      ProgressView(value: camera.progress ?? 0)
        .animation(.linear(duration: 0.4), value: camera.progress)
        .opacity(camera.progress == nil ? 0 : 1)
        .accessibilityHidden(camera.progress == nil)
    }
  }
}

struct Dashboard: View {
  let camera: CameraPreview
  var body: some View {
    GeometryReader { area in
      ScrollView {
        VStack(spacing: 22) {
          Incoming(camera: camera)
          Spacer(minLength: 0)
          if let url = Bundle.main.url(forResource: camera.name, withExtension: "png"),
            let source = CGImageSourceCreateWithURL(url as CFURL, nil),
            let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
          {
            Image(decorative: image, scale: 1).resizable().scaledToFit().padding(.horizontal, 26)
              .frame(maxWidth: 490, maxHeight: min(330, area.size.height * 0.35))
              .accessibilityHidden(true)
          }
          Text("FUJIFILM \(camera.name)").font(.title3.bold())
          Spacer(minLength: 0)
          VStack(spacing: 0) {
            info("Connection", "wifi", camera.link)
            Divider()
            info("Transfer", "arrow.down.circle", camera.service)
            Divider()
            info("Location", "location", camera.location)
          }.padding(.horizontal, 16).background(Color(white: 0.105), in: .rect(cornerRadius: 24))
        }.padding(20).frame(maxWidth: 600, minHeight: area.size.height).frame(maxWidth: .infinity)
      }
    }.background(.black).toolbar { CameraToolbar() }
  }

  private func info(_ name: String, _ symbol: String, _ value: String) -> some View {
    LabeledContent {
      Text(value).multilineTextAlignment(.trailing)
    } label: {
      Label(name, systemImage: symbol)
    }.padding(.vertical, 16)
  }
}

struct Gallery: View {
  @EnvironmentObject var session: Session
  let camera: CameraPreview
  private func send(_ input: PhotoInput) {
    session.send(.photo(camera: camera.name, input: input))
  }

  @ViewBuilder private var actions: some View {
    if camera.selecting {
      Button("Select All") { send(.selectVisible) }.frame(minHeight: 44)
    }
    Button(camera.importTitle, systemImage: "square.and.arrow.down") { send(.download) }
      .disabled(!camera.canImport).frame(minHeight: 44)
  }

  var body: some View {
    GeometryReader { area in
      let columns = area.size.width >= 650 ? 4 : 2
      ScrollView {
        VStack(spacing: 12) {
          ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
              ForEach(camera.filters, id: \.self) { name in
                let active = camera.filter == name
                Button {
                  send(.filter(name))
                } label: {
                  Text(name).font(.subheadline.weight(.medium))
                    .foregroundStyle(active ? .black : .white)
                    .padding(.horizontal, 13).padding(.vertical, 10)
                    .background(active ? Color.white : Color(white: 0.14), in: Capsule())
                    .frame(minHeight: 44)
                }.buttonStyle(.plain).accessibilityAddTraits(active ? .isSelected : [])
              }
            }.padding(.horizontal, 16)
          }
          if camera.days.isEmpty {
            ContentUnavailableView("No photos", systemImage: "photo.on.rectangle")
          }
          ForEach(camera.days, id: \.date) { day in
            HStack {
              Text(day.date).font(.headline)
              Spacer()
              Text(day.count).font(.subheadline).foregroundStyle(.secondary)
            }.padding(.horizontal, 16)
            LazyVGrid(
              columns: Array(repeating: GridItem(.flexible(), spacing: 2), count: columns),
              spacing: 2
            ) {
              ForEach(day.shots, id: \.id) { shot in
                Button {
                  send(.tap(shot.id))
                } label: {
                  FrameTile(shot: shot, selecting: camera.selecting)
                }.buttonStyle(.plain).accessibilityIdentifier(shot.filename)
              }
            }
          }
        }
      }
    }
    .safeAreaInset(edge: .bottom) {
      Group {
        if camera.progress != nil {
          Incoming(camera: camera).padding(.horizontal, 18).padding(.vertical, 8)
        } else {
          ViewThatFits(in: .horizontal) {
            HStack(spacing: 18) { actions }.fixedSize(horizontal: true, vertical: false)
            VStack(spacing: 2) { actions }
          }.font(.headline).padding(.horizontal, 16).frame(maxWidth: .infinity, minHeight: 50)
        }
      }.frame(maxWidth: 550)
        .background(.black.opacity(0.62), in: .rect(cornerRadius: 26))
        .background(.ultraThinMaterial, in: .rect(cornerRadius: 26))
        .padding(.horizontal, 12).padding(.vertical, 6)
    }
    .background(.black).navigationTitle("Review")
    .toolbar {
      CameraToolbar()
      ToolbarItem(placement: .primaryAction) {
        Button(camera.selectionTitle) { send(.select) }.accessibilityIdentifier("selectPhotos")
      }
    }
    .navigationDestination(
      isPresented: Binding(
        get: { camera.detail != nil }, set: { if !$0 { send(.close) } }
      )
    ) {
      if let shot = camera.detail { ShotView(shot: shot, send: send) }
    }
  }
}

private struct FrameTile: View {
  let shot: Shot
  let selecting: Bool
  var body: some View {
    SettingPhoto(id: shot.photo).aspectRatio(1.5, contentMode: .fit)
      .overlay {
        LinearGradient(
          colors: [.black.opacity(0.42), .clear, .black.opacity(0.72)],
          startPoint: .top, endPoint: .bottom)
      }.overlay {
        VStack {
          HStack {
            if shot.saved {
              Label("Saved", systemImage: "checkmark").font(.caption2.bold())
                .padding(.horizontal, 8).padding(.vertical, 4).background(
                  .black.opacity(0.48), in: Capsule())
            }
            Spacer()
            if shot.protected { Image(systemName: "lock.fill") }
            if shot.flagged { Image(systemName: "flag.fill") }
            if shot.rejected { Image(systemName: "xmark.circle.fill") }
            if selecting {
              Image(systemName: shot.selected ? "checkmark.circle.fill" : "circle")
                .font(.title3).foregroundStyle(shot.selected ? Color.accentColor : .white)
            }
          }
          Spacer()
          HStack {
            Text(shot.filename).monospacedDigit()
            Spacer(minLength: 2)
            Text(String(repeating: "★", count: Int(shot.rating))).foregroundStyle(.yellow)
          }.font(.caption.weight(.semibold)).minimumScaleFactor(0.7)
        }.padding(9).foregroundStyle(.white).shadow(radius: 2)
      }.contentShape(Rectangle())
      .accessibilityElement(children: .combine)
  }
}

private struct ShotView: View {
  let shot: Shot
  let send: (PhotoInput) -> Void
  var body: some View {
    ScrollView {
      VStack(spacing: 26) {
        SettingPhoto(id: shot.photo).aspectRatio(1.5, contentMode: .fit)
        HStack {
          ForEach(1...5, id: \.self) { star in
            Button {
              send(.rate(UInt8(star)))
            } label: {
              Image(systemName: star <= Int(shot.rating) ? "star.fill" : "star")
                .foregroundStyle(star <= Int(shot.rating) ? Color.yellow : .secondary)
                .font(.title2).frame(width: 44, height: 44)
            }.accessibilityLabel("\(star) stars")
          }
        }.buttonStyle(.plain)
        HStack(spacing: 24) {
          action(shot.flagged, "Flag", "flag", .flag)
          action(shot.rejected, "Reject", "xmark.circle", .reject)
          action(shot.protected, shot.protected ? "Unprotect" : "Protect", "lock", .protect)
        }
      }.frame(maxWidth: 780).frame(maxWidth: .infinity)
    }.background(.black).navigationTitle(shot.filename)
  }

  private func action(_ active: Bool, _ title: String, _ icon: String, _ event: PhotoInput)
    -> some View
  {
    Button {
      send(event)
    } label: {
      VStack(spacing: 7) {
        Image(systemName: active ? icon + ".fill" : icon).font(.title2)
        Text(title).font(.caption)
      }.frame(minWidth: 66, minHeight: 56).foregroundStyle(active ? Color.accentColor : .white)
    }.buttonStyle(.plain).accessibilityLabel(title).accessibilityAddTraits(
      active ? .isSelected : [])
  }
}
