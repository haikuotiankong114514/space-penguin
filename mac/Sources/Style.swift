import SwiftUI

extension Color {
  static let ice = Color(red: 0.26, green: 0.83, blue: 0.91)
  static let base = Color(red: 0.069, green: 0.082, blue: 0.108)
  static let sidebar = Color(red: 0.049, green: 0.061, blue: 0.083)
  static let panelFill = Color(red: 0.104, green: 0.123, blue: 0.157)
  static let hairline = Color.white.opacity(0.078)
}
struct Panel<Content: View>: View {
  let title: String
  let symbol: String
  let content: Content
  init(_ title: String, _ symbol: String, @ViewBuilder content: () -> Content) {
    self.title = title
    self.symbol = symbol
    self.content = content()
  }
  var body: some View {
    VStack(alignment: .leading, spacing: 14) {
      if !title.isEmpty {
        HStack(spacing: 9) {
          Image(systemName: symbol).foregroundStyle(Color.ice)
          Text(title).font(.system(size: 15, weight: .semibold))
        }
      }
      content
    }
    .padding(18).frame(maxWidth: .infinity, alignment: .leading)
    .background(Color.panelFill, in: RoundedRectangle(cornerRadius: 16))
    .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(Color.hairline))
  }
}
struct Level: View {
  let title: String
  @Binding var value: Int
  let range: ClosedRange<Int>
  let unit: String
  init(_ title: String, _ value: Binding<Int>, _ range: ClosedRange<Int>, unit: String = "%") {
    self.title = title
    _value = value
    self.range = range
    self.unit = unit
  }
  var body: some View {
    VStack(spacing: 3) {
      HStack {
        Text(title)
        Spacer()
        Text("\(value)\(unit)").monospacedDigit().foregroundStyle(Color.ice).fontWeight(.medium)
        Stepper(title, value: $value, in: range).labelsHidden().controlSize(.mini)
      }
      Slider(
        value: Binding(
          get: { Double(min(max(range.lowerBound, value), range.upperBound)) },
          set: { value = Int($0.rounded()) }),
        in: Double(range.lowerBound)...Double(max(range.lowerBound + 1, range.upperBound)), step: 1
      )
      .controlSize(.small).accessibilityLabel(title).disabled(range.lowerBound == range.upperBound)
    }
  }
}
struct CapsuleButton: ButtonStyle {
  var primary = false
  var small = false
  @Environment(\.isEnabled) private var enabled
  func makeBody(configuration: Configuration) -> some View {
    configuration.label.font(.system(size: small ? 12 : 13, weight: .semibold))
      .padding(.horizontal, small ? 11 : 15).frame(height: small ? 29 : 35)
      .foregroundStyle(primary ? Color.sidebar : Color.primary)
      .background(
        primary ? Color.ice : Color.white.opacity(0.075), in: RoundedRectangle(cornerRadius: 9)
      )
      .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(Color.hairline))
      .opacity(!enabled ? 0.38 : configuration.isPressed ? 0.68 : 1)
  }
}
