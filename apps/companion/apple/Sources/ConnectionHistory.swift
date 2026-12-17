import SwiftUI

struct ConnectionLink: View {
  @ObservedObject private var log = ConnectionLog.shared
  var body: some View {
    let recent = log.history.first { $0.connection > 0 || $0.failure || $0.pcContact }
    let last = log.history.first { $0.stage == 1 || $0.pcContact }
    let failed = recent?.failure == true
    let report = log.history.first { $0.isReport && $0.session == recent?.session && $0.connection == recent?.connection }
    NavigationLink {
      ConnectionHistory()
    } label: {
      VStack(alignment: .leading, spacing: 7) {
        HStack(spacing: 8) {
          Image(systemName: failed ? "exclamationmark.circle.fill" : "waveform.path.ecg")
            .foregroundStyle(failed ? Color.orange : Color.accentColor)
          Text("Connection History").font(.headline)
        }
        if let recent {
          let detail = recent.description
          let showDetail = !detail.isEmpty && detail != "Fujimod" && detail != "PC AUTO SAVE"
          Text(recent.title + (showDetail ? " · " + detail : ""))
            .font(.subheadline).foregroundStyle(failed ? Color.orange : Color.secondary)
            .fixedSize(horizontal: false, vertical: true)
        }
        if let report, failed, let code = report.fields["lastFailure"], code > 0 {
          Text("Camera’s previous failure · " + report.priorFailure)
            .font(.subheadline).foregroundStyle(.secondary)
        }
        if let last {
          TimelineView(.periodic(from: last.date, by: 1)) { _ in
            Text((last.pcContact ? "PC AUTO SAVE" : "Fujimod") + " · Last contact " + last.date.formatted(.relative(presentation: .numeric, unitsStyle: .abbreviated)))
          }.font(.caption).monospacedDigit().foregroundStyle(.secondary)
        }
      }.padding(.vertical, 3)
    }
  }
}

struct ConnectionHistory: View {
  @ObservedObject private var log = ConnectionLog.shared
  @State private var filter = 0
  @State private var confirm = false
  private var visible: [ConnectionEvent] {
    log.history.filter { row in
      if row.cause == 1 && row.id != log.history.first?.id { return false }
      switch filter {
      case 1: return row.pcContact || row.isReport || ["cameraPause","cameraResume","queueChange"].contains(row.event)
      case 2: return row.failure || (row.isReport && row.fields["lastFailure"] != 0)
      default: return true
      }
    }
  }
  private var export: String {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys]
    encoder.dateEncodingStrategy = .millisecondsSince1970
    return log.history.reversed().map { row in
      struct Line: Encodable { let event: ConnectionEvent; let title: String; let detail: String }
      let line = Line(event: row, title: row.title, detail: row.description)
      return (try? encoder.encode(line)).map { String(decoding: $0, as: UTF8.self) } ?? ""
    }.joined(separator: "\n")
  }
  var body: some View {
    let report = log.history.first(where: { $0.isReport })
    let last = log.history.first(where: { $0.stage == 1 })
    let verified = log.history.first(where: { $0.stage == 9 })
    List {
      Section("Phone") {
        LabeledContent("Fujimod · Last TCP connection", value: stamp(last))
        LabeledContent("PC AUTO SAVE · Last contact", value: stamp(log.history.first(where: { $0.pcContact })))
        LabeledContent("Last authenticated", value: stamp(verified))
        LabeledContent("Last receipt sent", value: stamp(log.history.first(where: { $0.stage == 25 })))
      }
      if let report {
        Section {
          LabeledContent("Last report", value: stamp(report))
          HStack {
            metric("Queued", report, "depth")
            Divider()
            metric("Retries", report, "retries")
            Divider()
            metric("Wi-Fi joins", report, "joins")
          }.padding(.vertical, 3)
          LabeledContent("Previous failure", value: report.priorFailure)
        } header: { Text("Camera · Unverified") }
      } else {
        Section("Camera") {
          Label("No camera report received", systemImage: "camera").foregroundStyle(.secondary)
        }
      }
      Section {
        Picker("Filter", selection: $filter) {
          Text("All").tag(0)
          Text("Camera").tag(1)
          Text("Errors").tag(2)
        }.pickerStyle(.segmented).listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
        if visible.isEmpty { Text("No matching events").foregroundStyle(.secondary) }
        ForEach(visible) { row in
          HStack(alignment: .top, spacing: 12) {
            Image(systemName: symbol(row)).frame(width: 20).foregroundStyle(color(row)).padding(.top, 2)
            VStack(alignment: .leading, spacing: 4) {
              Text(row.title).font(.subheadline.weight(.medium))
              if !row.description.isEmpty && row.description != "Completed" {
                Text(row.description).font(.subheadline)
                  .foregroundStyle(row.failure ? Color.orange : Color.secondary)
              }
              HStack(spacing: 6) {
                Text(row.date, format: .dateTime.hour().minute().second().secondFraction(.fractional(3)))
                if row.connection > 0 { Text("· #\(row.connection)") }
                if let attempt = row.fields["attempt"] { Text("· Attempt \(attempt)") }
              }.font(.caption.monospacedDigit()).foregroundStyle(.secondary)
            }.fixedSize(horizontal: false, vertical: true)
          }.padding(.vertical, 2)
        }
      } header: { Text("Timeline") }
    }
    .navigationTitle("Connection History").navigationBarTitleDisplayMode(.inline)
    .toolbar {
      Menu {
        ShareLink(item: export) { Label("Share History", systemImage: "square.and.arrow.up") }
        Button(role: .destructive) { confirm = true } label: { Label("Clear History", systemImage: "trash") }
      } label: { Image(systemName: "ellipsis.circle") }
    }
    .confirmationDialog("Clear connection history on this iPhone?", isPresented: $confirm, titleVisibility: .visible) {
      Button("Clear History", role: .destructive) { log.clear() }
    }
  }
  private func metric(_ label: String, _ row: ConnectionEvent, _ key: String) -> some View {
    VStack(spacing: 2) {
      Text("\(row.fields[key] ?? 0)").font(.title2.weight(.medium)).monospacedDigit()
      Text(label).font(.caption).foregroundStyle(.secondary)
    }.frame(maxWidth: .infinity)
  }
  private func stamp(_ row: ConnectionEvent?) -> String {
    guard let date = row?.date else { return "Never" }
    return date.formatted(date: Calendar.current.isDateInToday(date) ? .omitted : .abbreviated, time: .standard)
  }
  private func symbol(_ row: ConnectionEvent) -> String {
    if row.isReport { return "camera" }
    if row.failure { return "exclamationmark.circle.fill" }
    if row.stage == 9 { return "checkmark.shield.fill" }
    if row.event == "pc.complete" || row.event == "pc.registered" || row.stage == 25 || row.benchmarkDone || row.event == "photosSaved" { return "checkmark.circle.fill" }
    if row.stage == 1 { return "arrow.down.left.circle.fill" }
    if row.event == "network" { return "network" }
    return row.connection == 0 ? "iphone" : "arrow.left.arrow.right"
  }
  private func color(_ row: ConnectionEvent) -> Color {
    if row.failure { return .orange }
    if row.event == "pc.complete" || row.event == "pc.registered" || row.stage == 9 || row.stage == 25 || row.benchmarkDone || row.event == "photosSaved" { return .green }
    return row.connection == 0 ? .secondary : .accentColor
  }
}
