import AppKit
import SwiftUI

extension RGB {
  fileprivate var swatch: Color {
    Color(.sRGB, red: Double(r) / 255, green: Double(g) / 255, blue: Double(b) / 255)
  }
  fileprivate var hex: String { String(format: "#%02X%02X%02X", r, g, b) }
}

private struct LightStrip: Shape {
  func path(in rect: CGRect) -> Path {
    let w = rect.width
    let h = rect.height
    var path = Path()
    path.move(to: CGPoint(x: 0, y: 0))
    path.addLine(to: CGPoint(x: w * 0.17, y: h * 0.83))
    path.addQuadCurve(to: CGPoint(x: w * 0.23, y: h), control: CGPoint(x: w * 0.2, y: h))
    path.addLine(to: CGPoint(x: w * 0.77, y: h))
    path.addQuadCurve(to: CGPoint(x: w * 0.83, y: h * 0.83), control: CGPoint(x: w * 0.8, y: h))
    path.addLine(to: CGPoint(x: w, y: 0))
    return path
  }
}

private struct LightPreview: View {
  let light: Profile.Lighting
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var active = false
  @State private var start = Date()

  private var animate: Bool {
    !reduceMotion && active && light.brightness > 0
      && ["breathing", "rainbow", "reactive"].contains(light.mode)
  }

  private func strip(at t: TimeInterval) -> some View {
    let phase = (t * (0.15 + Double(light.speed) / 120)).truncatingRemainder(dividingBy: 1)
    let tint = light.color.swatch
    let hueRamp: [Color] = (0...8).map { i in
      let hue = (Double(i) / 10 + phase).truncatingRemainder(dividingBy: 1)
      return Color(hue: hue, saturation: 0.84, brightness: 1)
    }
    let gradient = LinearGradient(
      colors: light.mode == "rainbow" ? hueRamp : [tint, tint],
      startPoint: .leading, endPoint: .trailing)
    let intensity: Double
    switch light.mode {
    case "off": intensity = 0
    case "breathing": intensity = 0.58 + 0.42 * cos(phase * 2 * Double.pi)
    case "reactive": intensity = 0.1 + 0.9 * exp(-5 * phase)
    default: intensity = 1
    }
    let level = intensity * Double(light.brightness) / 100
    return ZStack {
      LightStrip().stroke(.white.opacity(0.12), style: .init(lineWidth: 10, lineCap: .round))
      LightStrip().stroke(.black.opacity(0.78), style: .init(lineWidth: 8, lineCap: .round))
      ZStack {
        LightStrip().stroke(gradient, lineWidth: 21).blur(radius: 14).opacity(0.44)
        LightStrip().stroke(gradient, lineWidth: 8).blur(radius: 4)
        LightStrip().stroke(gradient, style: .init(lineWidth: 4, lineCap: .round))
      }.opacity(level)
    }.frame(height: 29).padding(.horizontal, 32)
  }

  var body: some View {
    ZStack {
      LinearGradient(
        colors: [.white.opacity(0.048), .black.opacity(0.24)],
        startPoint: .top, endPoint: .bottom)
      TimelineView(.animation(minimumInterval: 1.0 / 24, paused: !animate)) { tick in
        strip(at: animate ? max(0, tick.date.timeIntervalSince(start)) : 0)
      }
      VStack(spacing: 0) {
        Text("VADER  4  PRO")
          .font(.system(size: 10, weight: .heavy, design: .rounded)).italic().tracking(2)
          .foregroundStyle(.white.opacity(0.65))
        Spacer()
        Text("模拟灯效").font(.caption).foregroundStyle(.secondary)
      }.padding(.vertical, 13)
    }
    .frame(height: 102).background(Color.sidebar)
    .clipShape(RoundedRectangle(cornerRadius: 11))
    .overlay(RoundedRectangle(cornerRadius: 11).strokeBorder(Color.hairline))
    .onAppear { active = NSApp.isActive }
    .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification))
    { _ in
      active = true
    }
    .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification))
    { _ in
      active = false
    }
  }
}

struct LightsPage: View {
  @Binding var profile: Profile

  private let palette = [
    RGB(r: 0, g: 180, b: 255), RGB(r: 105, g: 76, b: 255), RGB(r: 245, g: 78, b: 168),
    RGB(r: 255, g: 74, b: 55), RGB(r: 255, g: 186, b: 55), RGB(r: 42, g: 225, b: 136),
    RGB(r: 255, g: 255, b: 255),
  ]
  private var color: Binding<Color> {
    Binding(
      get: { profile.lighting.color.swatch },
      set: { chosen in
        guard let rgb = NSColor(chosen).usingColorSpace(.sRGB) else { return }
        func byte(_ v: CGFloat) -> Int { Int((min(1, max(0, v)) * 255).rounded()) }
        profile.lighting.color = RGB(
          r: byte(rgb.redComponent), g: byte(rgb.greenComponent),
          b: byte(rgb.blueComponent))
      })
  }

  private var colorControls: some View {
    HStack(spacing: 9) {
      ForEach(palette, id: \.hex) { rgb in
        Button {
          profile.lighting.color = rgb
        } label: {
          Circle().fill(rgb.swatch).frame(width: 19, height: 19)
            .padding(3).overlay(
              Circle().stroke(
                rgb == profile.lighting.color ? Color.white : .clear, lineWidth: 1.5))
        }.buttonStyle(.plain).help(rgb.hex).accessibilityLabel(rgb.hex)
      }
      Spacer(minLength: 2)
      ColorPicker("自定义颜色", selection: color, supportsOpacity: false)
        .labelsHidden().help("自定义颜色")
    }
  }

  var body: some View {
    HStack(alignment: .top, spacing: 16) {
      Panel("RGB 灯效", "light.max") {
        LightPreview(light: profile.lighting).id(profile.lighting.mode)
        Picker("灯效模式", selection: $profile.lighting.mode) {
          Text("关闭").tag("off")
          Text("常亮").tag("static")
          Text("呼吸").tag("breathing")
          Text("彩虹").tag("rainbow")
          Text("响应").tag("reactive")
        }.pickerStyle(.segmented).labelsHidden()
        VStack(spacing: 10) {
          HStack {
            Text("灯光颜色")
            Spacer()
            Text(profile.lighting.color.hex).font(.system(.body, design: .monospaced))
              .foregroundStyle(.secondary).textSelection(.enabled)
          }
          colorControls
        }.disabled(profile.lighting.mode == "off")
        Level("亮度", $profile.lighting.brightness, 0...100)
          .disabled(profile.lighting.mode == "off")
        Level("变化速度", $profile.lighting.speed, 0...100)
          .disabled(["off", "static"].contains(profile.lighting.mode))
        if profile.lighting.mode != "off"
          && (profile.lighting.brightness == 0
            || (profile.lighting.mode != "rainbow"
              && profile.lighting.color == RGB(r: 0, g: 0, b: 0)))
        {
          Text("当前亮度为零或颜色为黑色，灯带不会发光。")
            .font(.caption).foregroundStyle(.orange)
        }
        Text("更改模式或颜色会统一设置灯珠。仅调节亮度或速度可保留原有配色。")
          .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
      }
      VStack(spacing: 16) {
        Panel("握把振动", "waveform") {
          Level("左握把", $profile.rumble.grip_left, 0...100)
          Level("右握把", $profile.rumble.grip_right, 0...100)
        }
        Panel("扳机振动", "waveform.path") {
          Level("左扳机   LT", $profile.rumble.trigger_left, 0...100)
          Level("右扳机   RT", $profile.rumble.trigger_right, 0...100)
        }
        HStack {
          Text("强度设为 0 可单独关闭振动。").font(.caption).foregroundStyle(.secondary)
          Spacer()
          Button("全部关闭") {
            profile.rumble = .init(grip_left: 0, grip_right: 0, trigger_left: 0, trigger_right: 0)
          }.buttonStyle(CapsuleButton(small: true))
        }
      }.frame(maxWidth: .infinity)
    }
  }
}

struct GlobalPage: View {
  @ObservedObject var session: Session

  var body: some View {
    Group {
      if session.online, let g = Binding($session.global), session.initialGlobal != nil {
        VStack(spacing: 16) {
          HStack(alignment: .top, spacing: 16) {
            VStack(spacing: 16) {
              Panel("性能与休眠", "speedometer") {
                LabeledContent("回报率") {
                  Picker("回报率", selection: g.polling_rate_hz) {
                    ForEach([125, 250, 500, 1000], id: \.self) { rate in
                      Text("\(String(rate)) Hz").tag(rate)
                    }
                  }.labelsHidden().frame(width: 142)
                }
                Level("自动休眠", g.sleep_timeout_min, 0...120, unit: " 分钟")
                Toggle("扳机防抖", isOn: g.trigger_anti_jitter)
              }
              Panel("手柄状态 · 只读", "lock") {
                LabeledContent("按键映射", value: g.wrappedValue.keymap_enabled ? "已开启" : "已关闭")
                LabeledContent("快速切换配置", value: g.wrappedValue.shift_config_switch ? "已开启" : "已关闭")
              }
            }
            Panel("摇杆设置", "move.3d") {
              Text("采样精度")
              Picker("采样精度", selection: g.stick_resolution_bits) {
                ForEach(8...12, id: \.self) { bits in
                  Text("\(bits) 位").tag(bits)
                }
              }.pickerStyle(.segmented).labelsHidden()
              LabeledContent("中心灵敏度") {
                Picker("中心灵敏度", selection: g.stick_center_sensitivity) {
                  Text("高").tag(14)
                  Text("中").tag(17)
                  Text("低").tag(20)
                  let value = g.wrappedValue.stick_center_sensitivity
                  if ![14, 17, 20].contains(value) {
                    Text("当前值 \(value)").tag(value)
                  }
                }.labelsHidden().frame(width: 142)
              }
              LabeledContent("输出范围") {
                Picker("输出范围", selection: g.round_type) {
                  Text("圆形").tag(0)
                  Text("方形").tag(2)
                  let value = g.wrappedValue.round_type
                  if ![0, 2].contains(value) {
                    Text("当前值 \(value)").tag(value)
                  }
                }.labelsHidden().frame(width: 142)
              }
              Divider()
              Toggle("摇杆自动校正", isOn: g.stick_auto_correct)
              Toggle("抑制回弹", isOn: g.stick_rebounce_algorithm)
            }
          }.toggleStyle(.switch).controlSize(.small)
          HStack {
            Label("全局设置对四个配置槽同时生效。", systemImage: "info.circle")
              .foregroundStyle(.secondary)
            Spacer()
            Button("撤销更改") { session.global = session.initialGlobal }
              .buttonStyle(CapsuleButton())
            Button("保存全局设置") { session.saveGlobal() }
              .buttonStyle(CapsuleButton(primary: true))
          }.disabled(!session.globalEdited)
        }
      } else {
        Panel("读取手柄设置", "cable.connector") {
          Text(
            session.online
              ? "手柄没有返回全局设置。请检查连接并重试，仍可在其他页面编辑当前配置。"
              : "通过 USB 数据线或 2.4 GHz 接收器连接手柄后，可设置回报率、摇杆精度与休眠时间。蓝牙模式仅用于游戏输入。"
          )
          .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
          Button(session.online ? "重新读取" : "连接手柄") {
            session.connect(session.online ? session.slot : nil)
          }.buttonStyle(CapsuleButton(primary: true))
        }
      }
    }.disabled(session.busy != nil)
  }
}
