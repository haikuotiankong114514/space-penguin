import SwiftUI

extension Mapping {
  var label: String {
    switch action.type {
    case "disabled": return "禁用"
    case "macro": return "宏 \(action.id ?? 0)"
    case "gamepad_button": return keyName(action.button ?? physical)
    case "mouse_button": return "鼠标 · \(action.button ?? "")"
    case "keyboard_key": return "键盘 · \(action.key ?? "")"
    case "combo": return "组合键"
    default: return "默认"
    }
  }
  var canTurbo: Bool { action.type == "default" || action.type == "gamepad_button" }
}
struct ButtonsPage: View {
  @ObservedObject var session: Session
  #if SCREENSHOTS
    @State private var key = "m1"
  #else
    @State private var key = "a"
  #endif
  @State private var lastFront = "a"
  private var rear: RearButton? { RearButton.layout.first { $0.id == key } }
  private var mapping: Mapping { session.profile.mapping(key) }
  private var modified: Set<String> {
    Set(
      session.profile.buttons.mappings.filter {
        $0.action.type != "default" || $0.turbo?.enabled == true
      }.map(\.physical))
  }
  private func assign(_ action: Action) {
    var m = mapping
    m.action = action
    if !m.canTurbo { m.turbo = nil }
    session.profile.setMapping(m)
  }
  private func turbo(_ value: Turbo?) {
    var m = mapping
    m.turbo = value
    session.profile.setMapping(m)
  }
  private var actionMenu: some View {
    Menu {
      Button("默认功能") { assign(Action(type: "default")) }
      Button("禁用") { assign(Action(type: "disabled")) }
      Divider()
      ForEach(keys, id: \.self) { k in
        Button(keyName(k)) {
          assign(k == key ? Action(type: "default") : Action(type: "gamepad_button", button: k))
        }
      }
      Divider()
      ForEach(session.profile.macros.definitions) { d in
        let used = session.profile.macroKey(d.id)
        Button(
          "宏 \(d.id) · \(d.name)" + (!used.isEmpty && used != key ? "（\(keyName(used)) 已占用）" : "")
        ) { assign(Action(type: "macro", id: d.id)) }
        .disabled(!used.isEmpty && used != key)
      }
      Button("管理硬件宏…") { session.tab = .macros }
    } label: {
      Text(mapping.label)
    }.controlSize(.large).accessibilityLabel("映射为")
  }
  private var editor: some View {
    Panel("按键设置", "slider.horizontal.3") {
      HStack(spacing: 10) {
        Text(keyName(key)).font(.system(size: 16, weight: .bold, design: .rounded)).foregroundStyle(
          Color.ice
        )
        .frame(minWidth: 36).padding(.horizontal, 7).frame(height: 36)
        .background(Color.ice.opacity(0.1), in: RoundedRectangle(cornerRadius: 9))
        Image(systemName: "arrow.right").foregroundStyle(.secondary)
        actionMenu
      }
      if let rear {
        VStack(alignment: .leading, spacing: 5) {
          Label("正常握持 · " + rear.position, systemImage: "hand.raised").fontWeight(.medium)
            .foregroundStyle(Color.ice)
          Text("点击上方菜单指定按键或宏。若映射为 A，写入后按下此背键，在「输入测试」中会看到 A。")
            .font(.callout).foregroundStyle(.secondary).lineSpacing(2).fixedSize(
              horizontal: false, vertical: true)
        }
      }
      Divider()
      Toggle(
        "连发",
        isOn: Binding(get: { mapping.turbo?.enabled == true }, set: { turbo($0 ? Turbo() : nil) })
      )
      .toggleStyle(.switch).disabled(!mapping.canTurbo).controlSize(.small)
      if mapping.turbo?.enabled == true {
        Picker(
          "触发方式",
          selection: Binding(
            get: { mapping.turbo?.mode ?? "hold" },
            set: {
              var t = mapping.turbo ?? Turbo()
              t.mode = $0
              turbo(t)
            })
        ) {
          Text("按住连发").tag("hold")
          Text("单击切换").tag("toggle")
        }.pickerStyle(.segmented).labelsHidden()
        Level(
          "连发频率值",
          Binding(
            get: { mapping.turbo?.rate_hz ?? 10 },
            set: {
              var t = mapping.turbo ?? Turbo()
              t.rate_hz = $0
              turbo(t)
            }), 1...254, unit: "")
      } else {
        Text(mapping.canTurbo ? "开启后，可以按住按键连续触发，或单击切换连发状态。" : "禁用、宏及键鼠映射不支持连发。")
          .foregroundStyle(.secondary).font(.callout).lineSpacing(3).fixedSize(
            horizontal: false, vertical: true)
      }
      Spacer(minLength: 0)
      if mapping.action.type == "keyboard_key" || mapping.action.type == "mouse_button"
        || mapping.action.type == "combo"
      {
        Text("此文件含非板载映射，请更换为手柄按键或硬件宏。").foregroundStyle(.orange)
      }
      HStack {
        Button("恢复默认") {
          session.profile.setMapping(Mapping(physical: key, action: Action(type: "default")))
        }
        .buttonStyle(CapsuleButton(small: true)).disabled(!modified.contains(key))
        Spacer()
        Button("硬件宏…") { session.tab = .macros }.buttonStyle(.link)
      }
    }.frame(width: 282)
  }
  private var drawing: some View {
    VStack(spacing: 12) {
      if rear != nil {
        RearPad(selection: $key, profile: session.profile).frame(maxWidth: 500)
      } else {
        Pad(selection: $key, changed: modified).frame(maxWidth: 500)
      }
      HStack(spacing: 8) {
        Button {
          key = rear == nil ? "m1" : lastFront
        } label: {
          Label(rear == nil ? "背键说明" : "返回正面", systemImage: "arrow.triangle.2.circlepath")
        }.buttonStyle(CapsuleButton(small: true))
        ForEach(RearButton.layout) { item in
          let k = item.id
          Button {
            key = k
          } label: {
            HStack(spacing: 4) {
              Text(keyName(k)).font(.system(size: 13, weight: .semibold, design: .rounded))
              if modified.contains(k) { Circle().fill(.orange).frame(width: 6, height: 6) }
            }.frame(width: 56, height: 31).foregroundStyle(
              key == k ? .black : Color.white.opacity(0.9)
            )
            .background(
              key == k ? Color.ice : Color.white.opacity(0.09),
              in: RoundedRectangle(cornerRadius: 8))
          }.buttonStyle(.plain).help("正常握持 · " + item.position)
        }
      }
    }.onChange(of: key) { value in
      if !RearButton.layout.contains(where: { $0.id == value }) { lastFront = value }
    }.padding(.vertical, 17).padding(.horizontal, 12).frame(maxWidth: .infinity)
      .background(
        RadialGradient(
          colors: [.ice.opacity(0.09), .panelFill], center: .center, startRadius: 10, endRadius: 280
        ), in: RoundedRectangle(cornerRadius: 16)
      )
      .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(Color.hairline))
  }
  var body: some View {
    VStack(spacing: 16) {
      HStack(alignment: .top, spacing: 16) {
        drawing
        editor
      }.fixedSize(horizontal: false, vertical: true)
      Panel("全部按键  ·  \(modified.count) 个已调整", "square.grid.3x3") {
        LazyVGrid(
          columns: Array(repeating: GridItem(.flexible(), spacing: 10), count: 4), spacing: 9
        ) {
          ForEach(keys, id: \.self) { k in
            let m = session.profile.mapping(k)
            Button {
              key = k
              NotificationCenter.default.post(name: .jumpToMapping, object: nil)
            } label: {
              HStack(spacing: 6) {
                Text(keyName(k)).fontWeight(.medium)
                Spacer(minLength: 1)
                if m.turbo?.enabled == true {
                  Image(systemName: "bolt.fill").foregroundStyle(.yellow)
                }
                Text(m.label).lineLimit(1).foregroundStyle(
                  modified.contains(k) ? .orange : .secondary)
              }.padding(.horizontal, 12).frame(height: 36)
                .background(
                  k == key ? Color.ice.opacity(0.10) : Color.white.opacity(0.04),
                  in: RoundedRectangle(cornerRadius: 8)
                )
                .overlay(
                  RoundedRectangle(cornerRadius: 8).strokeBorder(
                    k == key ? .ice.opacity(0.65) : Color.clear))
            }.buttonStyle(.plain)
          }
        }
      }
    }
  }
}
extension Notification.Name { static let jumpToMapping = Notification.Name("JumpToMapping") }
