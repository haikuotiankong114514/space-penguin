import Foundation
import SwiftUI

struct RecentArchive: Identifiable {
  let url: URL
  let date: Date
  let label: String
  var id: URL { url }
  static func newest(_ root: URL) -> [RecentArchive] {
    let manager = FileManager.default
    guard
      let files = manager.enumerator(
        at: root,
        includingPropertiesForKeys: [
          .contentModificationDateKey, .isRegularFileKey, .isSymbolicLinkKey,
        ], options: [.skipsHiddenFiles, .skipsPackageDescendants])
    else { return [] }
    var entries = [RecentArchive]()
    for case let url as URL in files {
      guard url.pathExtension == "spbackup",
        let v = try? url.resourceValues(forKeys: [
          .contentModificationDateKey, .isRegularFileKey, .isSymbolicLinkKey,
        ]),
        v.isRegularFile == true, v.isSymbolicLink != true, let date = v.contentModificationDate
      else { continue }
      let parts = url.lastPathComponent.split(separator: "-")
      let label = (parts.count >= 3 && parts.first == "Slot") ? "配置槽 \(parts[1])" : "全局设置"
      entries.append(RecentArchive(url: url, date: date, label: label))
    }
    return Array(entries.sorted { $0.date > $1.date }.prefix(8))
  }
}

struct RecentPage: View {
  @ObservedObject var session: Session
  @State private var entries: [RecentArchive] = []
  private func refresh() {
    let root = Session.backups
    DispatchQueue.global(qos: .utility).async {
      let latest = RecentArchive.newest(root)
      DispatchQueue.main.async { entries = latest }
    }
  }
  var body: some View {
    VStack(spacing: 0) {
      if !entries.isEmpty {
        Panel("最近备份", "clock") {
          ForEach(entries) { item in
            HStack(spacing: 13) {
              Image(systemName: item.label == "全局设置" ? "slider.horizontal.3" : "square.stack")
                .foregroundStyle(.secondary)
              Text(item.label).fontWeight(.medium).frame(width: 82, alignment: .leading)
              Text(item.date.formatted(date: .numeric, time: .standard)).monospacedDigit()
                .foregroundStyle(.secondary)
              Spacer()
              Button("在访达中显示") { NSWorkspace.shared.activateFileViewerSelecting([item.url]) }
                .buttonStyle(.link)
              Button("打开…") { session.open(item.url) }.buttonStyle(CapsuleButton(small: true))
            }
          }
        }
      }
    }.onAppear { refresh() }.onChange(of: session.lastBackup) { _ in refresh() }
  }
}
