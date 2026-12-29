import AppKit
import SwiftUI

struct Workspace: View {
  @ObservedObject var session: Session
  @ObservedObject var monitor: GameMonitor

  @ViewBuilder private func group(_ title: String, _ items: [Tab]) -> some View {
    Text(title).font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary).padding(
      .leading, 13
    ).padding(.top, 12).padding(.bottom, 4)
    ForEach(items) { item in
      let selected = session.tab == item
      Button {
        session.tab = item
      } label: {
        HStack(spacing: 11) {
          Image(systemName: item.icon).font(.system(size: 15, weight: .medium)).frame(width: 21)
          Text(item.rawValue).font(.system(size: 14, weight: selected ? .semibold : .regular))
          Spacer()
          if item == .monitor && monitor.connected {
            Circle().fill(.mint).frame(width: 7, height: 7)
          }
          if item == .general && session.globalEdited {
            Circle().fill(.orange).frame(width: 7, height: 7)
          }
        }.padding(.horizontal, 12).frame(height: 37).foregroundStyle(
          selected ? Color.ice : Color.white.opacity(0.83)
        )
        .background(
          selected ? Color.ice.opacity(0.13) : Color.clear, in: RoundedRectangle(cornerRadius: 9)
        ).contentShape(Rectangle())
      }.buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
    }
  }
  private var sidebar: some View {
    VStack(alignment: .leading, spacing: 3) {
      HStack(spacing: 9) {
        Image(nsImage: NSApplication.shared.applicationIconImage).resizable().frame(
          width: 41, height: 41)
        VStack(alignment: .leading, spacing: 3) {
          Text("Space Penguin").font(.system(size: 16, weight: .bold, design: .rounded))
          Text("VADER 4 PRO").font(.system(size: 10, weight: .bold, design: .rounded)).tracking(1.6)
            .foregroundStyle(.secondary)
        }
      }.padding(.leading, 3).padding(.bottom, 8)
      group("配置编辑", [.buttons, .sticks, .triggers, .gyro, .macros, .lights])
      group("设备", [.monitor, .general, .files])
      Spacer(minLength: 6)
      VStack(alignment: .leading, spacing: 9) {
        HStack(spacing: 7) {
          Circle().fill(session.stale ? .orange : session.online ? .mint : .gray).frame(
            width: 7, height: 7)
          Text(session.stale ? "需要重新读取" : session.device?.connection ?? "离线编辑").fontWeight(
            .semibold)
          Spacer()
          if session.device != nil {
            Button {
              session.disconnect()
            } label: {
              Image(systemName: "eject")
            }.buttonStyle(.plain).help("断开配置会话，保留编辑")
          }
        }
        Text(session.online ? "固件  \(session.device?.firmware_version ?? "—")" : "板载配置需 USB 线或接收器")
          .foregroundStyle(.secondary).font(.caption)
        Button {
          session.connect()
        } label: {
          Label(
            session.device != nil ? "重新读取" : "连接并读取",
            systemImage: session.device != nil ? "arrow.clockwise" : "cable.connector"
          )
          .frame(maxWidth: .infinity)
        }.buttonStyle(CapsuleButton(small: true)).keyboardShortcut("r", modifiers: .command)
      }.padding(12).background(Color.white.opacity(0.055), in: RoundedRectangle(cornerRadius: 12))
    }.padding(.top, 38).padding(.horizontal, 14).padding(.bottom, 16).frame(width: 214)
      .frame(maxHeight: .infinity).background(Color.sidebar)
  }
  private var toolbar: some View {
    HStack(spacing: 11) {
      HStack(spacing: 8) {
        Image(systemName: "square.stack.3d.up").foregroundStyle(Color.ice)
        if session.online {
          Menu("配置 \(session.slot)") {
            ForEach(1...4, id: \.self) { n in
              Button("配置 \(n)" + (n == session.device?.active_slot ? "   ·   使用中" : "")) {
                session.connect(n)
              }
            }
          }.frame(width: 79).help("读取一个配置槽，不改变活动槽")
        } else {
          Text("本地配置").foregroundStyle(.secondary)
        }
        Divider().frame(height: 17)
        TextField("配置名称", text: $session.profile.name)
          .textFieldStyle(.plain).fontWeight(.medium).frame(
            minWidth: 84, idealWidth: 140, maxWidth: 180
          )
          .foregroundStyle(
            session.profile.name.utf16.count > 10 && session.profile.name != session.original.name
              ? Color.orange : .primary
          )
          .help("配置名最多 10 个 UTF-16 单元")
        if session.edited { Circle().fill(.orange).frame(width: 7, height: 7).help("与原配置不同") }
      }.padding(.horizontal, 11).frame(height: 35).background(
        Color.white.opacity(0.063), in: RoundedRectangle(cornerRadius: 9))
      if session.online {
        if session.slot != session.device?.active_slot {
          Button("启用此槽") { session.changeSlot() }.buttonStyle(CapsuleButton(small: true))
        } else {
          Text("使用中").foregroundStyle(.mint).font(.caption)
        }
      }
      Spacer(minLength: 0)
      Button {
        session.loadFile()
      } label: {
        Label("导入", systemImage: "square.and.arrow.down")
      }.buttonStyle(CapsuleButton())
      Menu {
        Button("导出 JSON…") { session.exportFile("json") }
        Button("导出 TOML…") { session.exportFile("toml") }
        Button("导出已读原始快照 BIN…") { session.exportSnapshot() }.disabled(!session.online)
        Divider()
        Button("撤销配置改动") { session.reset(false) }.disabled(!session.edited)
        Button("载入默认模板") { session.reset(true) }
      } label: {
        Label("导出", systemImage: "square.and.arrow.up")
      }.menuStyle(.borderlessButton).fixedSize().padding(.horizontal, 12)
        .frame(height: 35).background(
          Color.white.opacity(0.075), in: RoundedRectangle(cornerRadius: 9))
      Button {
        session.preview()
      } label: {
        Label(
          session.online ? "预览并写入" : "检查配置",
          systemImage: session.online ? "arrow.up.to.line" : "checkmark.circle")
      }.buttonStyle(CapsuleButton(primary: true)).disabled(session.stale)
    }.padding(.horizontal, 24).frame(height: 69)
  }
  private var heading: some View {
    HStack(spacing: 12) {
      Text(session.tab.rawValue).font(.system(size: 25, weight: .bold))
      if session.tab == .buttons {
        Text("选择手柄上的按键或下方列表进行编辑。").font(.callout).foregroundStyle(.secondary)
      }
      Spacer()
      if monitor.connected && session.tab != .monitor {
        Button {
          session.tab = .monitor
        } label: {
          HStack(spacing: 7) {
            Image(systemName: "gamecontroller.fill").foregroundStyle(.mint)
            Text(monitor.name).lineLimit(1)
            Image(systemName: "chevron.right").font(.caption)
          }.foregroundStyle(.secondary).font(.callout)
        }.buttonStyle(.plain).help("查看实时输入")
      }
    }
  }
  @ViewBuilder private var bodyContent: some View {
    switch session.tab {
    case .buttons: ButtonsPage(session: session)
    case .sticks: AxisPage(pair: $session.profile.sticks, isStick: true)
    case .triggers: AxisPage(pair: $session.profile.triggers, isStick: false)
    case .gyro: GyroPage(gyro: $session.profile.gyro)
    case .macros: MacrosPage(profile: $session.profile)
    case .lights: LightsPage(profile: $session.profile)
    case .general: GlobalPage(session: session)
    case .files: FilesPage(session: session)
    case .monitor: MonitorPage(monitor: monitor)
    }
  }
  var body: some View {
    HStack(spacing: 0) {
      sidebar
      Divider()
      VStack(spacing: 0) {
        toolbar
        Divider()
        ScrollViewReader { proxy in
          ScrollView {
            VStack(alignment: .leading, spacing: 18) {
              heading.id("start")
              bodyContent
            }.frame(maxWidth: 1040, alignment: .leading).padding(.horizontal, 24).padding(
              .vertical, 20
            ).frame(maxWidth: .infinity)
          }.id(session.tab)
            .onReceive(NotificationCenter.default.publisher(for: .jumpToMapping)) { _ in
              withAnimation { proxy.scrollTo("start", anchor: .top) }
            }
        }
        Divider()
        HStack(spacing: 9) {
          Image(systemName: session.problem ? "exclamationmark.triangle.fill" : "info.circle")
            .foregroundStyle(session.problem ? .orange : .secondary)
          Text(session.status).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            .help(session.status)
          Spacer()
          if session.edited {
            Button("撤销配置改动") { session.reset(false) }.buttonStyle(.link)
          }
          if let url = session.lastBackup {
            Button("显示备份") { NSWorkspace.shared.activateFileViewerSelecting([url]) }.buttonStyle(
              .link)
          }
        }.font(.system(size: 12)).padding(.horizontal, 22).frame(height: 38)
      }.frame(maxWidth: .infinity, maxHeight: .infinity)
    }.disabled(session.busy != nil)
      .background(Color.base)
      .overlay {
        if let busy = session.busy {
          ZStack {
            Color.black.opacity(0.38)
            VStack(spacing: 14) {
              ProgressView().controlSize(.regular)
              Text(busy + "…").fontWeight(.semibold)
              Text("请保持手柄连接").font(.caption).foregroundStyle(.secondary)
            }.padding(32).background(Color.panelFill, in: RoundedRectangle(cornerRadius: 18))
              .shadow(radius: 24)
          }
        }
      }.ignoresSafeArea().preferredColorScheme(.dark).tint(.ice).accentColor(.ice)
  }
}

struct FilesPage: View {
  @ObservedObject var session: Session
  var body: some View {
    VStack(spacing: 16) {
      HStack(alignment: .top, spacing: 16) {
        Panel("备份四个槽位", "externaldrive.badge.plus") {
          Text("从手柄逐槽读取原始数据和灯光信息，另存可读取的全局设置。保留每次备份，互不覆盖。").foregroundStyle(.secondary).lineSpacing(
            4)
          Button("立即备份") { session.backUp() }.buttonStyle(CapsuleButton(primary: true)).disabled(
            !session.online)
        }
        Panel("恢复备份", "clock.arrow.circlepath") {
          Text("选择 .spbackup 文件。完整恢复需相同手柄、连接方式、固件和槽位。也可以只导入可编辑字段。").foregroundStyle(.secondary)
            .lineSpacing(4)
          Button("选择备份…") { session.loadFile(backup: true) }.buttonStyle(CapsuleButton())
        }
      }
      RecentPage(session: session)
      Panel("本机存储", "folder") {
        Text("~/Library/Application Support/Space Penguin/Backups").font(
          .system(.body, design: .monospaced)
        ).textSelection(.enabled)
        Text("每次改写前，应用自动保存原配置。请妥善保管包含设备标识的备份文件。").foregroundStyle(.secondary)
        Button("在访达中打开") { session.folder() }.buttonStyle(CapsuleButton())
      }
      Panel("连接说明", "cable.connector") {
        Text("蓝牙可用于输入测试。读写配置时，请接上 USB 数据线或 2.4 GHz 接收器，并保持手柄开机。")
        Text("如果 macOS 的 Xbox 驱动占用接口，可以授权应用在单次操作中临时接管设备。此时游戏输入会暂停，操作结束后恢复。无线写入每次都需确认。")
          .foregroundStyle(.secondary).lineSpacing(4)
      }
    }.fixedSize(horizontal: false, vertical: true)
  }
}
