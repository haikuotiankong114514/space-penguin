import SwiftUI

// Buttons are real controls over a scalable faceplate. Text alternatives are also
// available in the complete list below, including the four rear buttons.
private struct Shell: Shape {
  func path(in r: CGRect) -> Path {
    var p = Path()
    p.move(to: CGPoint(x: 124, y: 41))
    p.addCurve(
      to: .init(x: 54, y: 103), control1: .init(x: 88, y: 41), control2: .init(x: 65, y: 62))
    p.addCurve(
      to: .init(x: 22, y: 258), control1: .init(x: 39, y: 152), control2: .init(x: 20, y: 207))
    p.addCurve(
      to: .init(x: 88, y: 284), control1: .init(x: 23, y: 303), control2: .init(x: 59, y: 312))
    p.addCurve(
      to: .init(x: 151, y: 211), control1: .init(x: 114, y: 259), control2: .init(x: 119, y: 226))
    p.addCurve(
      to: .init(x: 349, y: 211), control1: .init(x: 179, y: 219), control2: .init(x: 321, y: 219))
    p.addCurve(
      to: .init(x: 412, y: 284), control1: .init(x: 381, y: 226), control2: .init(x: 386, y: 259))
    p.addCurve(
      to: .init(x: 478, y: 258), control1: .init(x: 441, y: 312), control2: .init(x: 477, y: 303))
    p.addCurve(
      to: .init(x: 446, y: 103), control1: .init(x: 480, y: 207), control2: .init(x: 461, y: 152))
    p.addCurve(
      to: .init(x: 376, y: 41), control1: .init(x: 435, y: 62), control2: .init(x: 412, y: 41))
    p.addQuadCurve(to: .init(x: 124, y: 41), control: .init(x: 250, y: 48))
    p.closeSubpath()
    return p.applying(.init(scaleX: r.width / 500, y: r.height / 310))
  }
}
private struct Grip: Shape {
  func path(in r: CGRect) -> Path {
    var p = Path()
    p.move(to: CGPoint(x: 52, y: 109))
    p.addCurve(
      to: .init(x: 140, y: 215), control1: .init(x: 48, y: 161), control2: .init(x: 93, y: 187))
    p.addLine(to: .init(x: 88, y: 301))
    p.addLine(to: .init(x: 0, y: 321))
    p.addLine(to: .init(x: 0, y: 105))
    p.closeSubpath()
    return p
  }
}
private struct Hit: Identifiable {
  var id: String
  var x, y, w, h: CGFloat
  var text: String
  var color: Color
  init(
    _ key: String, _ x: CGFloat, _ y: CGFloat, _ w: CGFloat = 33, _ h: CGFloat? = nil,
    _ text: String? = nil, _ color: Color = .white
  ) {
    id = key
    self.x = x
    self.y = y
    self.w = w
    self.h = h ?? w
    self.text = text ?? key.uppercased()
    self.color = color
  }
}
private let front = [
  Hit("lt", 124, 16, 62, 25), Hit("lb", 124, 43, 96, 23), Hit("rt", 376, 16, 62, 25),
  Hit("rb", 376, 43, 96, 23),
  Hit("ls", 115, 110, 73), Hit("rs", 309, 173, 73),
  Hit("x", 345, 105, 34, nil, nil, .cyan), Hit("y", 381, 74, 34, nil, nil, .yellow),
  Hit("b", 417, 105, 34, nil, nil, .pink), Hit("a", 381, 136, 34, nil, nil, .green),
  Hit("c", 378, 176, 28), Hit("z", 415, 160, 28),
  Hit("dpad_up", 186, 144, 27, nil, "▲"), Hit("dpad_down", 186, 198, 27, nil, "▼"),
  Hit("dpad_left", 159, 171, 27, nil, "◀"), Hit("dpad_right", 213, 171, 27, nil, "▶"),
  Hit("start", 296, 89, 38, 22, "☰"), Hit("select", 204, 89, 38, 22, "◫"),
  Hit("home", 250, 90, 34, nil, "⌂"), Hit("menu", 250, 139, 26, nil, "M"),
]
private struct PadButton: View {
  let hit: Hit
  let active: Bool
  let changed: Bool
  let pick: () -> Void
  @State private var hover = false
  var body: some View {
    let stick = hit.w == 73
    let dpad = hit.id.hasPrefix("dpad_")
    let shape = RoundedRectangle(cornerRadius: dpad ? 5 : hit.h / 2)
    Button(action: pick) {
      ZStack {
        shape.fill(Color.black.opacity(0.75)).shadow(color: .black.opacity(0.55), radius: 3, y: 3)
        if stick {
          Circle().strokeBorder(
            AngularGradient(
              colors: [.gray, .white, .gray, .white.opacity(0.4), .white, .gray], center: .center),
            lineWidth: 3)
          Circle().strokeBorder(Color.black, lineWidth: 4).padding(4)
        }
        shape.fill(
          LinearGradient(
            colors: active
              ? [.ice, .ice.opacity(0.82)]
              : [Color(white: hover ? 0.4 : 0.25), Color(white: 0.09)], startPoint: .top,
            endPoint: .bottom)
        )
        .overlay(
          shape.strokeBorder(
            active || hover ? .ice : Color.white.opacity(0.25), lineWidth: active ? 2 : 1)
        )
        .padding(stick ? 10 : 1.5)
        if stick { Circle().strokeBorder(Color.white.opacity(0.14), lineWidth: 1.5).padding(15) }
        Text(hit.text).font(
          .system(size: dpad ? 11 : hit.text.count > 1 ? 12 : 16, weight: .bold, design: .rounded)
        )
        .foregroundStyle(active ? Color.sidebar : hit.color.opacity(0.91))
        if changed {
          Circle().fill(.orange).frame(width: 8, height: 8).offset(
            x: hit.w * 0.34, y: -hit.h * 0.34)
        }
      }.frame(width: hit.w, height: hit.h).contentShape(shape)
    }.buttonStyle(.plain).onHover { hover = $0 }.help(keyName(hit.id))
      .accessibilityLabel(keyName(hit.id)).accessibilityAddTraits(active ? .isSelected : [])
  }
}
struct Pad: View {
  @Binding var selection: String
  let changed: Set<String>
  var body: some View {
    GeometryReader { geo in
      let scale = min(geo.size.width / 500, geo.size.height / 310)
      ZStack {
        Shell().fill(
          LinearGradient(
            colors: [Color(white: 0.29), Color(white: 0.135), Color(white: 0.08)], startPoint: .top,
            endPoint: .bottom)
        )
        .shadow(color: .black.opacity(0.57), radius: 10, y: 10)
        HStack(spacing: 0) {
          Grip().fill(Color.black.opacity(0.35))
          Grip().fill(Color.black.opacity(0.35)).scaleEffect(x: -1, y: 1)
        }.clipShape(Shell())
        Shell().stroke(Color.white.opacity(0.24), lineWidth: 1.5)
        Shell().stroke(Color.black.opacity(0.35), lineWidth: 3).scaleEffect(0.98)
        Circle().fill(Color(white: 0.11)).frame(width: 85, height: 85).position(x: 186, y: 171)
        RoundedRectangle(cornerRadius: 5).fill(Color(white: 0.18)).frame(width: 29, height: 29)
          .position(x: 186, y: 171)
        Capsule().fill(
          LinearGradient(colors: [.blue, .ice, .mint], startPoint: .leading, endPoint: .trailing)
        )
        .frame(width: 90, height: 3).shadow(color: .ice, radius: 6).position(x: 250, y: 61)
        ForEach(front) { h in
          PadButton(hit: h, active: h.id == selection, changed: changed.contains(h.id)) {
            selection = h.id
          }
          .position(x: h.x, y: h.y)
        }
      }.frame(width: 500, height: 310).scaleEffect(scale).position(
        x: geo.size.width / 2, y: geo.size.height / 2)
    }.aspectRatio(500 / 310, contentMode: .fit)
  }
}

/// Rear view with the same scale and selection binding as the front.
struct RearPad: View {
  @Binding var selection: String
  let profile: Profile

  private func paddle(_ item: RearButton) -> some View {
    let active = item.id == selection
    let m = profile.mapping(item.id)
    return Button {
      selection = item.id
    } label: {
      VStack(spacing: 3) {
        Text(keyName(item.id)).font(.system(size: 18, weight: .bold, design: .rounded))
        Text(m.label).font(.system(size: 11, weight: .medium)).lineLimit(1).minimumScaleFactor(0.75)
      }.foregroundStyle(active ? Color.sidebar : Color.primary)
        .frame(width: item.outer ? 57 : 51, height: item.outer ? 74 : 60)
        .background(
          LinearGradient(
            colors: active ? [.ice, .mint] : [Color(white: 0.26), Color(white: 0.12)],
            startPoint: .top, endPoint: .bottom), in: RoundedRectangle(cornerRadius: 14)
        )
        .overlay(
          RoundedRectangle(cornerRadius: 14).strokeBorder(
            active ? Color.ice : Color.white.opacity(0.23))
        )
        .shadow(
          color: active ? .ice.opacity(0.42) : .black.opacity(0.7), radius: active ? 8 : 4, y: 2
        )
        .overlay(alignment: .topTrailing) {
          if m.action.type != "default" || m.turbo?.enabled == true {
            Circle().fill(.orange).frame(width: 8, height: 8).padding(4)
          }
        }
    }.buttonStyle(.plain).help("\(item.position) · \(m.label)")
      .accessibilityLabel("\(keyName(item.id))，\(item.position)，\(m.label)")
      .accessibilityAddTraits(active ? .isSelected : [])
  }

  var body: some View {
    GeometryReader { geo in
      let scale = min(geo.size.width / 500, geo.size.height / 310)
      ZStack {
        ForEach([false, true], id: \.self) { right in
          Text(right ? "LT" : "RT").font(.system(size: 13, weight: .bold)).foregroundStyle(
            .secondary
          )
          .frame(width: 76, height: 51).background(
            Color(white: 0.16), in: RoundedRectangle(cornerRadius: 19)
          )
          .overlay(RoundedRectangle(cornerRadius: 19).strokeBorder(Color.white.opacity(0.2)))
          .position(x: right ? 380 : 120, y: 34)
        }
        Shell().fill(
          LinearGradient(
            colors: [Color(white: 0.255), Color(white: 0.118), Color(white: 0.07)],
            startPoint: .top, endPoint: .bottom)
        )
        .shadow(color: .black.opacity(0.55), radius: 10, y: 9)
        HStack(spacing: 0) {
          Grip().fill(Color.black.opacity(0.26))
          Grip().fill(Color.black.opacity(0.26)).scaleEffect(x: -1, y: 1)
        }.clipShape(Shell())
        Shell().stroke(Color.white.opacity(0.25), lineWidth: 1.4)
        Text("背面   ·   扳机朝上").font(.system(size: 13, weight: .medium)).foregroundStyle(.secondary)
          .position(x: 250, y: 22)
        ForEach([false, true], id: \.self) { right in
          let xx: CGFloat = right ? 370 : 130
          Capsule().fill(Color.black.opacity(0.5)).frame(width: 48, height: 16)
            .overlay(
              Capsule().fill(Color(white: 0.45)).frame(width: 22, height: 11).offset(
                x: right ? -9 : 9)
            )
            .rotationEffect(.degrees(right ? 14 : -14)).position(x: xx, y: 71)
          Text(right ? "左手" : "右手").font(.system(size: 13, weight: .bold)).foregroundStyle(
            .secondary
          )
          .position(x: right ? 346 : 154, y: 101)
        }
        VStack(spacing: 7) {
          Capsule().fill(.black.opacity(0.65)).frame(width: 43, height: 16)
            .overlay(Capsule().fill(Color.gray).frame(width: 16, height: 11))
          Text("模式拨杆").font(.system(size: 11)).foregroundStyle(.secondary)
        }.position(x: 250, y: 151)
        ForEach(RearButton.layout) { item in
          let dx: CGFloat = item.outer ? 128 : 63
          paddle(item).position(x: 250 + (item.hand == "右手" ? -dx : dx), y: 151)
        }
        VStack(spacing: 5) {
          Text("背面按键说明").font(.system(size: 15, weight: .semibold))
          Text("外侧靠握把，内侧靠拨杆").font(.system(size: 13)).foregroundStyle(.secondary)
        }.position(x: 250, y: 261)
      }.frame(width: 500, height: 310).scaleEffect(scale)
        .position(x: geo.size.width / 2, y: geo.size.height / 2)
    }.aspectRatio(500 / 310, contentMode: .fit)
  }
}
