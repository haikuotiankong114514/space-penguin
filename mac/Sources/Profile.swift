import Foundation

// The wire names match the upstream serde profile format, including tagged actions.
struct Point: Codable, Equatable {
  var x, y: Int
  init(_ x: Int, _ y: Int) {
    self.x = x
    self.y = y
  }
}
struct Axis: Codable, Equatable {
  var inner_deadzone, outer_deadzone: Int
  var curve: [Point]
  var circularity: String?
  var anti_deadzone, center_sensitivity: Int?
  var invert_x, invert_y: Bool?
  var force_feedback: Force?
  struct Force: Codable, Equatable {
    var mode: String
    var start, end, resistance, press_level, vibration_level, vibration_frequency, match_start,
      lock, stroke, frequency: Int?
  }
}
struct Action: Codable, Equatable {
  var type: String
  var button: String?
  var id: Int?
  var key: String?
  var buttons: [String]?
}
struct Turbo: Codable, Equatable {
  var enabled = true
  var rate_hz = 10
  var mode = "hold"
}
struct Mapping: Codable, Equatable {
  var physical: String
  var action: Action
  var turbo: Turbo?
}
struct Step: Codable, Equatable {
  var type: String
  var button: String?
  var ms: Int?
}
struct Definition: Codable, Equatable, Identifiable {
  var id: Int
  var name: String
  var trigger_mode: String
  var steps: [Step]
}
struct Gyro: Codable, Equatable {
  var output_mode: String
  var activation: Action
  var sensitivity_x, sensitivity_y, deadzone: Int
  var invert_x, invert_y, racing_mode: Bool
  var curve: [Point]
}
struct RGB: Codable, Equatable {
  var r, g, b: Int
}
struct Profile: Codable, Equatable {
  struct Basic: Codable, Equatable {
    var active_slot, polling_rate_hz, sleep_timeout_min: Int
    var swap_ab_xy: Bool
  }
  struct Buttons: Codable, Equatable { var mappings: [Mapping] }
  struct Macros: Codable, Equatable { var definitions: [Definition] }
  struct Pair: Codable, Equatable { var left, right: Axis }
  struct Lighting: Codable, Equatable {
    var mode: String
    var color: RGB
    var brightness, speed: Int
  }
  struct Rumble: Codable, Equatable { var grip_left, grip_right, trigger_left, trigger_right: Int }
  var schema_version: Int
  var name: String
  var basic: Basic
  var buttons: Buttons
  var sticks, triggers: Pair
  var gyro: Gyro
  var lighting: Lighting
  var rumble: Rumble
  var macros: Macros
  func mapping(_ key: String) -> Mapping {
    buttons.mappings.first { $0.physical == key }
      ?? Mapping(physical: key, action: Action(type: "default"))
  }
  mutating func setMapping(_ m: Mapping) {
    buttons.mappings.removeAll { $0.physical == m.physical }
    if m.action.type != "default" || m.turbo?.enabled == true { buttons.mappings.append(m) }
  }
}
struct Global: Codable, Equatable {
  var keymap_enabled, trigger_anti_jitter, stick_auto_correct: Bool
  var sleep_timeout_min: Int
  var shift_config_switch: Bool
  var polling_rate_hz, stick_resolution_bits, stick_center_sensitivity: Int
  var stick_rebounce_algorithm: Bool
  var round_type: Int
}
struct Device: Codable, Equatable {
  var model, mode, firmware_version: String
  var active_slot, vid, pid: Int
  var wireless: Bool { mode == "wireless_dongle" }
  var connection: String {
    wireless ? "2.4 GHz" : mode == "wired_x_input" ? "USB · XInput" : "USB · DInput"
  }
}
struct Response: Decodable {
  var profile: Profile?
  var info: Device?
  var global: Global?
  var identity: String?
  var slot: Int?
  var baseline: [Int]?
  var count: Int?
  var changes, warnings: [String]?
  var text, backup, error: String?
}
struct Request: Encodable {
  var op: String
  var slot: Int?
  var identity: String?
  var baseline: [Int]?
  var profile: Profile?
  var global, original: Global?
  var text, format: String?
  var wireless: Bool?
  var restore: String?
}
let keys = [
  "m1", "m2", "m3", "m4", "c", "z", "a", "b", "x", "y", "lb", "rb", "lt", "rt", "ls", "rs",
  "dpad_up", "dpad_down", "dpad_left", "dpad_right", "start", "select", "home", "menu",
]
func keyName(_ key: String) -> String {
  [
    "dpad_up": "十字键 ↑", "dpad_down": "十字键 ↓", "dpad_left": "十字键 ←", "dpad_right": "十字键 →",
    "select": "Select", "start": "Start", "menu": "Menu", "home": "Home",
  ][key] ?? key.uppercased()
}

// Viewed from behind, with the triggers still at the top. Each hand label
// refers to the hand that operates the button when playing, not the viewer.
struct RearButton: Identifiable, Equatable {
  let id: String
  let hand: String
  let outer: Bool
  var position: String { hand + (outer ? "外侧" : "内侧") }
  static let layout = [
    RearButton(id: "m1", hand: "右手", outer: true),
    RearButton(id: "m3", hand: "右手", outer: false),
    RearButton(id: "m4", hand: "左手", outer: false),
    RearButton(id: "m2", hand: "左手", outer: true),
  ]
}
