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

private struct ImportProgressRow: View {
  @EnvironmentObject private var session: Session
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  let camera: CameraPreview
  let transfer: ImportProgress

  var body: some View {
    HStack(spacing: 12) {
      SettingPhoto(id: transfer.photo).frame(width: 40, height: 36)
        .clipShape(.rect(cornerRadius: 8))
      VStack(alignment: .leading, spacing: 1) {
        Text(camera.status).font(.subheadline.weight(.semibold))
        Text(transfer.subtitle).font(.footnote).foregroundStyle(.primary.opacity(0.82))
      }.monospacedDigit().fixedSize(horizontal: false, vertical: true)
      Spacer(minLength: 0)
      Button {
        session.send(.photo(camera: camera.name, input: .pause))
      } label: {
        ZStack {
          Circle().stroke(.secondary.opacity(0.25), lineWidth: 3)
          Circle().trim(from: 0, to: transfer.fraction)
            .stroke(Color.accentColor, style: StrokeStyle(lineWidth: 3, lineCap: .round))
            .rotationEffect(.degrees(-90))
            .animation(reduceMotion ? nil : .linear(duration: 0.35), value: transfer.fraction)
          Image(systemName: transfer.paused ? "play.fill" : "pause.fill")
            .font(.system(size: 13, weight: .bold))
        }.frame(width: 34, height: 34).frame(width: 44, height: 44).contentShape(Circle())
      }.buttonStyle(.plain).accessibilityLabel(transfer.action)
        .accessibilityIdentifier("transfer")
    }
  }
}

extension View {
  @ViewBuilder func reviewAccessory(_ session: Session) -> some View {
    #if os(iOS) && compiler(>=6.2)
      if #available(iOS 26.1, *), useTabAccessory {
        let camera = session.view.preview
        self.tabViewBottomAccessory(
          isEnabled: session.view.tab == .review && camera?.detail == nil && camera?.transfer != nil
        ) {
          if let camera, let transfer = camera.transfer {
            ImportProgressRow(camera: camera, transfer: transfer).padding(.horizontal, 12)
          }
        }
      } else {
        self
      }
    #else
      self
    #endif
  }
}

private var useTabAccessory: Bool {
  #if os(iOS) && compiler(>=6.2)
    if #available(iOS 26.1, *) { return UIDevice.current.userInterfaceIdiom == .phone }
  #endif
  return false
}

struct Dashboard: View {
  let camera: CameraPreview
  var body: some View {
    GeometryReader { area in
      ScrollView {
        VStack(spacing: 22) {
          Group {
            if let transfer = camera.transfer {
              ImportProgressRow(camera: camera, transfer: transfer)
            } else {
              HStack {
                Circle().fill(camera.connected ? Color.green : Color.secondary).frame(
                  width: 8, height: 8)
                Text(camera.status).font(.subheadline.weight(.medium))
                Spacer()
              }
            }
          }.frame(minHeight: 48)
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
    }.background(.black).toolbar {
      CameraToolbar()
      if let battery = camera.battery {
        ToolbarItem(placement: .primaryAction) {
          Label(
            "\(battery)%", systemImage: battery > 70 ? "battery.75percent" : "battery.50percent"
          )
          .labelStyle(.titleAndIcon).font(.subheadline).monospacedDigit()
          .accessibilityLabel("Camera battery \(battery)%")
        }
      }
    }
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
  @State private var confirmingTrash = false
  @EnvironmentObject var session: Session
  let camera: CameraPreview
  private func send(_ input: PhotoInput) {
    session.send(.photo(camera: camera.name, input: input))
  }

  private var download: some View {
    Button(camera.importTitle, systemImage: "square.and.arrow.down") { send(.download) }
      .labelStyle(.titleAndIcon).disabled(!camera.canImport)
  }

  @ViewBuilder private var controls: some View {
    if let transfer = camera.transfer, !useTabAccessory {
      let row = ImportProgressRow(camera: camera, transfer: transfer)
        .padding(.horizontal, 16).padding(.vertical, 6).frame(maxWidth: 560)
      if #available(iOS 26, macOS 26, *) {
        row.glassEffect(.regular, in: .rect(cornerRadius: 28))
      } else {
        row.background(.regularMaterial, in: .rect(cornerRadius: 24))
      }
    }
    if camera.selecting {
      ViewThatFits(in: .horizontal) {
        HStack(spacing: 8) {
          selectAll.fixedSize()
          Spacer(minLength: 0)
          importSelection.fixedSize()
          Spacer(minLength: 0)
          trash.fixedSize()
        }
        VStack(spacing: 8) {
          HStack {
            selectAll
            Spacer()
            trash
          }
          importSelection
        }
      }.frame(maxWidth: 560)
    } else if camera.transfer == nil {
      Group {
        if #available(iOS 26, macOS 26, *) {
          download.buttonStyle(.glass)
        } else {
          download.buttonStyle(.bordered)
        }
      }.controlSize(.large)
    }
  }

  @ViewBuilder private var selectAll: some View {
    let button = Button("Select All") { send(.selectVisible) }.disabled(camera.days.isEmpty)
    if #available(iOS 26, macOS 26, *) {
      button.buttonStyle(.glass)
    } else {
      button.buttonStyle(.bordered)
    }
  }

  @ViewBuilder private var trash: some View {
    let button = Button("Trash", systemImage: "trash", role: .destructive) {
      confirmingTrash = true
    }.labelStyle(.iconOnly).disabled(camera.trashConfirmation == nil)
    if #available(iOS 26, macOS 26, *) {
      button.buttonStyle(.glass)
    } else {
      button.buttonStyle(.bordered)
    }
  }

  @ViewBuilder private var importSelection: some View {
    if #available(iOS 26, macOS 26, *) {
      download.buttonStyle(.glassProminent)
    } else {
      download.buttonStyle(.borderedProminent)
    }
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
      .overlay(alignment: .bottom) {
        // Keep white labels legible when a bright photo scrolls under the glass.
        LinearGradient(
          colors: [.clear, .black.opacity(0.58), .black.opacity(0.75)],
          startPoint: .top, endPoint: .bottom
        )
        .frame(height: area.safeAreaInsets.bottom + 80)
        .ignoresSafeArea(edges: .bottom).allowsHitTesting(false)
      }
    }
    .safeAreaInset(edge: .bottom, spacing: 0) {
      VStack(spacing: 8) { controls }
        .padding(.horizontal, 16).padding(.vertical, 8)
    }
    .alert(camera.trashConfirmation ?? "", isPresented: $confirmingTrash) {
      Button("Delete", role: .destructive) { send(.trash) }
      Button("Cancel", role: .cancel) {}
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
        Button {
          send(.protect)
        } label: {
          VStack(spacing: 7) {
            Image(systemName: shot.protected ? "lock.fill" : "lock").font(.title2)
            Text(shot.protected ? "Unprotect" : "Protect").font(.caption)
          }.frame(minWidth: 66, minHeight: 56)
            .foregroundStyle(shot.protected ? Color.accentColor : .white)
        }.buttonStyle(.plain).accessibilityLabel(shot.protected ? "Unprotect" : "Protect")
          .accessibilityAddTraits(shot.protected ? .isSelected : [])
      }.frame(maxWidth: 780).frame(maxWidth: .infinity)
    }.background(.black).navigationTitle(shot.filename)
  }
}
