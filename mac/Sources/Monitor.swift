import AppKit
import Combine
import GameController
import SwiftUI

/// Only discovery changes are published to the app shell. Input samples stay
/// within the visible monitor page and cannot select a device for flash I/O.
@MainActor
final class GameMonitor: ObservableObject {
  @Published private(set) var devices: [GCController] = []
  @Published private(set) var selected: GCController?
  private var discovery: AnyCancellable?

  var connected: Bool { selected != nil }
  var name: String { selected.map(Self.displayName) ?? "未检测到游戏手柄" }

  init() {
    let center = NotificationCenter.default
    discovery = Publishers.MergeMany([
      center.publisher(for: .GCControllerDidConnect),
      center.publisher(for: .GCControllerDidDisconnect),
      center.publisher(for: NSApplication.didBecomeActiveNotification),
      center.publisher(for: .GCControllerUserCustomizationsDidChange),
    ])
    .receive(on: DispatchQueue.main)
    .sink { [weak self] _ in self?.refresh() }
    refresh()
  }

  func refresh() {
    let current = GCController.controllers().filter { $0.extendedGamepad != nil }
    if devices.map(ObjectIdentifier.init) != current.map(ObjectIdentifier.init) {
      devices = current
    }
    if let selected, current.contains(where: { $0 === selected }) { return }
    if selected !== current.first { selected = current.first }
  }

  func choose(_ controller: GCController) {
    guard devices.contains(where: { $0 === controller }) else { return }
    selected = controller
  }

  static func displayName(_ controller: GCController) -> String {
    if let name = controller.vendorName, !name.isEmpty { return name }
    return controller.productCategory
  }
}

private struct InputSample: Equatable {
  struct Stick: Equatable {
    let x: Float
    let y: Float
    let trigger: Float

    init(_ stick: GCControllerDirectionPad, _ trigger: GCControllerButtonInput) {
      func normalized(_ value: Float) -> Float {
        value.isFinite ? min(1, max(-1, value)) : 0
      }
      x = normalized(stick.xAxis.value)
      y = normalized(stick.yAxis.value)
      self.trigger = max(0, normalized(trigger.value))
    }
  }
  let left: Stick
  let right: Stick
  let buttons: [String: Bool]
  let battery: Int?

  init(_ gamepad: GCExtendedGamepad) {
    left = Stick(gamepad.leftThumbstick, gamepad.leftTrigger)
    right = Stick(gamepad.rightThumbstick, gamepad.rightTrigger)
    var state = [
      "A": gamepad.buttonA.isPressed, "B": gamepad.buttonB.isPressed,
      "X": gamepad.buttonX.isPressed, "Y": gamepad.buttonY.isPressed,
      "LB": gamepad.leftShoulder.isPressed, "RB": gamepad.rightShoulder.isPressed,
      "↑": gamepad.dpad.up.isPressed, "↓": gamepad.dpad.down.isPressed,
      "←": gamepad.dpad.left.isPressed, "→": gamepad.dpad.right.isPressed,
      "Menu": gamepad.buttonMenu.isPressed,
    ]
    state["Home"] = gamepad.buttonHome?.isPressed
    state["View"] = gamepad.buttonOptions?.isPressed
    state["LS"] = gamepad.leftThumbstickButton?.isPressed
    state["RS"] = gamepad.rightThumbstickButton?.isPressed
    buttons = state

    if let source = gamepad.controller?.battery, source.batteryState != .unknown,
      (0...1).contains(source.batteryLevel)
    {
      battery = Int((source.batteryLevel * 100).rounded())
    } else {
      battery = nil
    }
  }
}

struct MonitorPage: View {
  @ObservedObject var monitor: GameMonitor

  var body: some View {
    VStack(alignment: .leading, spacing: 16) {
      if let device = monitor.selected, let pad = device.extendedGamepad {
        HStack(spacing: 10) {
          Image(systemName: "gamecontroller.fill").foregroundStyle(Color.ice)
          if monitor.devices.count > 1 {
            Menu(monitor.name) {
              ForEach(Array(monitor.devices.enumerated()), id: \.offset) { idx, item in
                Button("\(idx + 1) · \(GameMonitor.displayName(item))") { monitor.choose(item) }
              }
            }
            .fixedSize()
          } else {
            Text(monitor.name).fontWeight(.semibold)
          }
          Spacer()
          Text("系统游戏输入 · 只读").foregroundStyle(.secondary)
        }
        LiveInput(pad: pad).id(ObjectIdentifier(pad))
        Text("显示 macOS 收到的游戏输入。背键和 C、Z 可能只显示映射后的按键。蓝牙连接可测试输入，读写板载配置请使用 USB 数据线或接收器。")
          .foregroundStyle(.secondary).font(.callout).fixedSize(horizontal: false, vertical: true)
      } else {
        Panel("等待游戏手柄", "gamecontroller") {
          Text("请在系统设置中连接蓝牙手柄，或接入支持游戏输入的 USB 设备。macOS 识别到兼容手柄后，这里会自动显示按键、摇杆和扳机状态。")
            .fixedSize(horizontal: false, vertical: true)
          Text("此页仅测试游戏输入。读取板载配置需要使用 USB 数据线或接收器。")
            .foregroundStyle(.secondary)
          Button("重新检测", action: monitor.refresh)
            .buttonStyle(CapsuleButton())
        }
      }
    }
  }
}

private struct LiveInput: View {
  let pad: GCExtendedGamepad
  @State private var sample: InputSample
  @State private var active = false

  init(pad: GCExtendedGamepad) {
    self.pad = pad
    _sample = State(initialValue: InputSample(pad))
  }

  private func updateActivity() {
    active = NSApp.isActive && NSApp.occlusionState.contains(.visible)
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 14) {
      HStack(spacing: 14) {
        StickReadout(label: "左摇杆", trigger: "LT", stick: sample.left)
        StickReadout(label: "右摇杆", trigger: "RT", stick: sample.right)
      }
      Panel("按键与方向键", "circle.grid.3x3.fill") {
        HStack(spacing: 12) {
          diamond(["↑", "←", "→", "↓"])
          Spacer()
          VStack(spacing: 7) {
            HStack(spacing: 7) {
              ForEach(["LB", "LS", "RS", "RB"], id: \.self) { key($0, width: 54) }
            }
            HStack(spacing: 7) {
              ForEach(["View", "Home", "Menu"], id: \.self) { key($0, width: 74) }
            }
          }
          Spacer()
          diamond(["Y", "X", "B", "A"])
        }.padding(.horizontal, 12)
        HStack {
          Circle().fill(active ? Color.ice : Color.secondary).frame(width: 7, height: 7)
          Text(active ? "按下手柄按键，查看对应高亮" : "窗口未激活，已暂停刷新")
          Spacer()
          if let level = sample.battery {
            Label("电量 \(level)%", systemImage: "battery.50")
          } else {
            Text("未上报电量")
          }
        }
        .foregroundStyle(.secondary).font(.callout)
      }
    }
    .onAppear(perform: updateActivity)
    .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification))
    { _ in updateActivity() }
    .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification))
    { _ in active = false }
    .onReceive(
      NotificationCenter.default.publisher(for: NSApplication.didChangeOcclusionStateNotification)
    ) { _ in updateActivity() }
    // SwiftUI cancels this task when another page is selected, the device
    // disconnects or the app is hidden. No background GC events requested.
    .task(id: active) { @MainActor in
      guard active else { return }
      while !Task.isCancelled {
        let next = InputSample(pad)
        if sample != next { sample = next }
        do { try await Task.sleep(nanoseconds: 16_666_667) } catch { return }
      }
    }
  }

  private func key(_ label: String, width: CGFloat = 35) -> some View {
    let pressed = sample.buttons[label] == true
    return Text(label)
      .font(.system(size: 13, weight: .semibold, design: .rounded))
      .frame(width: width, height: 29)
      .foregroundStyle(pressed ? Color.sidebar : .primary)
      .background(
        pressed ? Color.ice : .white.opacity(0.065), in: RoundedRectangle(cornerRadius: 8)
      )
      .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color.hairline))
      .opacity(sample.buttons[label] == nil ? 0.30 : 1)
      .accessibilityValue(sample.buttons[label] == nil ? "不可用" : pressed ? "按下" : "松开")
  }

  private func diamond(_ labels: [String]) -> some View {
    VStack(spacing: 0) {
      key(labels[0])
      HStack(spacing: 28) {
        key(labels[1])
        key(labels[2])
      }
      key(labels[3])
    }
  }
}

private struct StickReadout: View {
  let label: String
  let trigger: String
  let stick: InputSample.Stick

  var body: some View {
    Panel(label, "scope") {
      HStack(spacing: 24) {
        ZStack {
          Circle().fill(Color.sidebar.opacity(0.75))
          Circle().strokeBorder(Color.ice.opacity(0.42))
          Circle().strokeBorder(
            Color.white.opacity(0.18), style: StrokeStyle(lineWidth: 1, dash: [3, 4])
          )
          .padding(32)
          Rectangle().fill(Color.white.opacity(0.16)).frame(height: 1)
          Rectangle().fill(Color.white.opacity(0.16)).frame(width: 1)
          Circle().fill(Color.ice).frame(width: 11, height: 11)
            .shadow(color: Color.ice.opacity(0.55), radius: 6)
            .offset(x: 62 * CGFloat(stick.x), y: -62 * CGFloat(stick.y))
        }
        .frame(width: 124, height: 124).accessibilityHidden(true)
        VStack(spacing: 10) {
          LabeledContent("X", value: String(format: "%+.3f", stick.x))
          LabeledContent("Y", value: String(format: "%+.3f", stick.y))
          Divider()
          LabeledContent(trigger, value: "\(Int((stick.trigger * 100).rounded()))%")
          GeometryReader { proxy in
            Capsule().fill(Color.white.opacity(0.10))
            Capsule().fill(Color.ice).frame(width: CGFloat(stick.trigger) * proxy.size.width)
          }
          .frame(height: 7)
        }
        .monospacedDigit()
      }
    }
  }
}
