import SwiftUI

// Curve values are stored as percentages. Keep an imported curve untouched until an edit.
// The hardware stores at most two intermediate points, in nondecreasing X and Y order.
private enum ResponseShape: String, CaseIterable {
  case linear = "线性"
  case fine = "精准"
  case fast = "快速"

  func points(start: Int, end: Int) -> [Point] {
    let y: (Int, Int)
    switch self {
    case .linear: y = (33, 67)
    case .fine: y = (16, 50)
    case .fast: y = (50, 84)
    }
    let range = Double(end - start)
    return [
      Point(start, 0), Point(start + Int((range / 3).rounded()), y.0),
      Point(start + Int((range * 2 / 3).rounded()), y.1), Point(end, 100),
    ]
  }
}

private struct CurveEditor: View {
  @Binding var points: [Point]
  let low: Int
  let high: Int
  @State private var held: Int?

  // Two-point imports describe a straight line. Three-point profiles have one
  // control handle; expose a second only after the user requests one.
  var nodes: [Point] {
    if points.count <= 2 {
      return [Point(low, 0), Point((low + high) / 2, 50), Point(high, 100)]
    }
    return [Point(low, 0)]
      + points.dropFirst().dropLast().map {
        Point(min(high, max(low, $0.x)), $0.y)
      } + [Point(high, 100)]
  }

  func move(_ i: Int, x: Int, y: Int) {
    var next = nodes
    guard i > 0, i < next.count - 1 else { return }
    let before = next[i - 1]
    let after = next[i + 1]
    next[i] = Point(max(before.x, min(x, after.x)), max(before.y, min(y, after.y)))
    points = next
  }

  func changeCount() {
    var next = nodes
    if next.count == 4 {
      next.remove(at: 2)
    } else {
      let i = next[1].x < (high + low) / 2 ? 2 : 1
      let a = next[i - 1]
      let b = next[i]
      next.insert(Point((a.x + b.x) / 2, (a.y + b.y) / 2), at: i)
    }
    points = next
  }

  private func coordinate(_ p: Point, _ size: CGSize) -> CGPoint {
    CGPoint(x: CGFloat(p.x) * size.width / 100, y: size.height * CGFloat(100 - p.y) / 100)
  }

  @ViewBuilder private var graph: some View {
    GeometryReader { geo in
      let size = geo.size
      let pathNodes = nodes
      let handles = 1..<(pathNodes.count - 1)
      Canvas { context, extent in
        let w = extent.width
        let h = extent.height
        var grid = Path()
        for i in 0...4 {
          let x = CGFloat(i) * w / 4
          let y = CGFloat(i) * h / 4
          grid.move(to: CGPoint(x: x, y: 0))
          grid.addLine(to: CGPoint(x: x, y: h))
          grid.move(to: CGPoint(x: 0, y: y))
          grid.addLine(to: CGPoint(x: w, y: y))
        }
        context.stroke(grid, with: .color(.white.opacity(0.12)), lineWidth: 0.7)
        var guide = Path()
        guide.move(to: CGPoint(x: 0, y: h))
        guide.addLine(to: CGPoint(x: w, y: 0))
        context.stroke(
          guide, with: .color(.white.opacity(0.32)), style: StrokeStyle(lineWidth: 1, dash: [4, 4]))
        for (start, end) in [(0, low), (high, 100)] where end > start {
          let band = CGRect(
            x: CGFloat(start) * w / 100, y: 0, width: CGFloat(end - start) * w / 100, height: h)
          context.fill(Path(band), with: .color(.white.opacity(0.06)))
        }
        var line = Path()
        line.move(to: CGPoint(x: 0, y: h))
        for node in pathNodes { line.addLine(to: coordinate(node, extent)) }
        line.addLine(to: CGPoint(x: w, y: 0))
        var shade = line
        shade.addLine(to: CGPoint(x: w, y: h))
        shade.closeSubpath()
        context.fill(
          shade,
          with: .linearGradient(
            Gradient(colors: [Color.ice.opacity(0.29), Color.ice.opacity(0.03)]),
            startPoint: .zero, endPoint: CGPoint(x: 0, y: h)))
        context.stroke(
          line, with: .color(.ice),
          style: StrokeStyle(lineWidth: 2.5, lineCap: .round, lineJoin: .round))
      }
      ForEach(handles, id: \.self) { i in
        Circle().fill(held == i ? Color.ice : .panelFill)
          .overlay(Circle().stroke(Color.ice, lineWidth: 2.5))
          .frame(width: held == i ? 15 : 12, height: held == i ? 15 : 12)
          .shadow(color: .ice.opacity(0.4), radius: 4)
          .position(coordinate(pathNodes[i], size))
      }
      // Single gesture surface keeps the same handle selected across redraws.
      Color.clear.contentShape(Rectangle()).gesture(
        DragGesture(minimumDistance: 1).onChanged { d in
          guard size.width > 0, size.height > 0 else { return }
          func distance(_ i: Int) -> CGFloat {
            let p = coordinate(pathNodes[i], size)
            return hypot(p.x - d.startLocation.x, p.y - d.startLocation.y)
          }
          guard var index = held ?? handles.min(by: { distance($0) < distance($1) }) else { return }
          if held == nil && pathNodes.count == 4 && pathNodes[1] == pathNodes[2] {
            index = d.translation.width - d.translation.height > 0 ? 2 : 1
          }
          held = index
          let x = Int((100 * d.location.x / size.width).rounded())
          let y = Int((100 - 100 * d.location.y / size.height).rounded())
          move(index, x: x, y: y)
        }.onEnded { _ in held = nil })
    }
    .frame(height: 139)
    .padding(11)
    .background(Color.base, in: RoundedRectangle(cornerRadius: 10))
    .help("拖动圆点调整响应曲线，横轴为输入，纵轴为输出。")
  }

  private func coordinateControl(_ i: Int, _ axis: WritableKeyPath<Point, Int>, _ name: String)
    -> some View
  {
    let pts = nodes
    // A queued stepper update can race removal of the second point.
    let index = min(i, pts.count - 2)
    let bounds = pts[index - 1][keyPath: axis]...pts[index + 1][keyPath: axis]
    let value = Binding<Int>(
      get: {
        let p = nodes
        return i < p.count - 1 ? p[i][keyPath: axis] : 0
      },
      set: { n in
        let p = nodes
        guard i < p.count - 1 else { return }
        var node = p[i]
        node[keyPath: axis] = n
        move(i, x: node.x, y: node.y)
      })
    return HStack(spacing: 5) {
      Text(name).foregroundStyle(.secondary)
      Text("\(pts[index][keyPath:axis])%").monospacedDigit().frame(width: 43, alignment: .trailing)
      Stepper("控制点 \(i) \(name)", value: value, in: bounds).labelsHidden().controlSize(.small)
    }
  }

  var body: some View {
    VStack(spacing: 10) {
      HStack {
        Text("响应曲线").fontWeight(.medium)
        Spacer()
        ForEach(ResponseShape.allCases, id: \.self) { shape in
          Button(shape.rawValue) { points = shape.points(start: low, end: high) }.controlSize(
            .small)
        }
      }
      graph
      HStack {
        Text("拖动圆点或微调数值").foregroundStyle(.secondary)
        Spacer()
        Button(nodes.count == 4 ? "移除点 2" : "增加控制点") { changeCount() }
          .buttonStyle(.plain).foregroundStyle(Color.ice)
      }.font(.caption)
      ForEach(1..<(nodes.count - 1), id: \.self) { i in
        HStack {
          Text("点 \(i)").foregroundStyle(Color.ice).fontWeight(.medium)
          Spacer()
          coordinateControl(i, \.x, "输入")
          Spacer()
          coordinateControl(i, \.y, "输出")
        }.font(.system(size: 12))
      }
    }
  }
}

struct AxisPage: View {
  @Binding var pair: Profile.Pair
  let isStick: Bool

  var body: some View {
    HStack(alignment: .top, spacing: 16) {
      AxisPanel(axis: $pair.left, isStick: isStick, left: true)
      AxisPanel(axis: $pair.right, isStick: isStick, left: false)
    }
  }
}

private struct AxisPanel: View {
  @Binding var axis: Axis
  let isStick: Bool
  let left: Bool
  var title: String {
    isStick ? (left ? "左摇杆" : "右摇杆") : (left ? "左扳机 · LT" : "右扳机 · RT")
  }

  private func threshold(_ inner: Bool) -> Binding<Int> {
    Binding(
      get: { inner ? axis.inner_deadzone : axis.outer_deadzone },
      set: { n in
        var copy = axis
        if inner { copy.inner_deadzone = n } else { copy.outer_deadzone = n }
        let start = copy.inner_deadzone
        let end = copy.outer_deadzone
        guard start < end else { return }
        copy.curve = copy.curve.map { Point(min(end, max(start, $0.x)), $0.y) }
        if copy.curve.count >= 2 {
          copy.curve[0] = Point(start, 0)
          copy.curve[copy.curve.count - 1] = Point(end, 100)
        }
        axis = copy
      })
  }

  var body: some View {
    Panel(title, isStick ? "scope" : "gauge.with.dots.needle.50percent") {
      CurveEditor(points: $axis.curve, low: axis.inner_deadzone, high: axis.outer_deadzone)
      Divider()
      Level("起始死区", threshold(true), 0...min(isStick ? 50 : 99, max(0, axis.outer_deadzone - 1)))
        .help("在此位置之前不输出信号。")
      Level(
        "满量程位置", threshold(false), min(100, max(isStick ? 50 : 1, axis.inner_deadzone + 1))...100
      )
      .help("达到此位置后输出 100%。")
      if isStick {
        Picker(
          "外圈形状",
          selection: Binding(get: { axis.circularity ?? "radial" }, set: { axis.circularity = $0 })
        ) {
          Text("圆形").tag("radial")
          Text("方形").tag("square")
        }.pickerStyle(.segmented)
      }
    }
  }
}

struct GyroPage: View {
  @Binding var gyro: Gyro

  private var activation: Binding<String> {
    Binding(
      get: { gyro.activation.type },
      set: { type in
        gyro.activation = Action(
          type: type, button: type == "always_on" ? nil : gyro.activation.button ?? "lt")
      })
  }
  private var button: Binding<String> {
    Binding(
      get: { gyro.activation.button ?? "lt" },
      set: { button in
        if gyro.activation.type != "always_on" { gyro.activation.button = button }
      })
  }
  private func endpoint(_ first: Bool) -> Binding<Int> {
    Binding(
      get: { (first ? gyro.curve.first?.x : gyro.curve.last?.x) ?? (first ? 0 : 100) },
      set: { value in
        var curve = gyro.curve
        guard curve.count >= 2 else { return }
        let start = first ? value : curve[0].x
        let end = first ? curve[curve.count - 1].x : value
        guard start < end else { return }
        curve = curve.map { Point(min(end, max(start, $0.x)), $0.y) }
        curve[0] = Point(start, 0)
        curve[curve.count - 1] = Point(end, 100)
        gyro.curve = curve
      })
  }
  private var modePanel: some View {
    Panel("体感映射", "gyroscope") {
      Picker("输出到", selection: $gyro.output_mode) {
        Text("关闭").tag("off")
        Text("左摇杆").tag("left_stick")
        Text("右摇杆").tag("right_stick")
        if gyro.output_mode == "mouse" { Text("鼠标（需电脑模拟）").tag("mouse") }
      }.pickerStyle(.segmented)
      if gyro.output_mode == "off" {
        Text("选择目标摇杆后，转动手柄即可控制该摇杆。")
          .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
      } else if gyro.output_mode == "mouse" {
        Text("鼠标模式依赖电脑端软件。使用板载配置时，请改选摇杆。")
          .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
      }
      Picker("使用模式", selection: $gyro.racing_mode) {
        Text("射击").tag(false)
        Text("竞速").tag(true)
      }.pickerStyle(.segmented)
      Picker("激活方式", selection: activation) {
        Text("始终开启").tag("always_on")
        Text("按住").tag("hold_button")
        Text("按下切换").tag("toggle_button")
      }
      if gyro.activation.type != "always_on" {
        Picker("激活按键", selection: button) {
          ForEach(keys, id: \.self) { Text(keyName($0)).tag($0) }
        }
      }
      Divider()
      Level("水平灵敏度", $gyro.sensitivity_x, 1...200)
      Level("垂直灵敏度", $gyro.sensitivity_y, 1...200)
      Level("体感死区", $gyro.deadzone, 0...50, unit: "")
    }
  }

  var body: some View {
    HStack(alignment: .top, spacing: 16) {
      modePanel
      Panel("体感输出", "chart.xyaxis.line") {
        CurveEditor(
          points: $gyro.curve, low: gyro.curve.first?.x ?? 0, high: gyro.curve.last?.x ?? 100)
        Divider()
        let lo = gyro.curve.first?.x ?? 0
        let hi = gyro.curve.last?.x ?? 100
        Level("曲线起点", endpoint(true), 0...max(0, hi - 1))
        Level("曲线终点", endpoint(false), min(100, lo + 1)...100)
      }
    }
  }
}
