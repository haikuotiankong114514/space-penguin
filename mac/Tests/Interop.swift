// From mac/, build this command with Sources/{Profile,Session}.swift and
// -parse-as-library. Its sole argument is the absolute path to penguin-bridge.
// The executable under test can be taken directly from the finished .app.
import Foundation

@main
struct Interop {
    private let executable: URL

    static func main() {
        do {
            let args = CommandLine.arguments
            guard args.count == 2, args[1].hasPrefix("/"),
                  FileManager.default.isExecutableFile(atPath: args[1]) else {
                throw Failure("Usage: Interop /absolute/path/to/penguin-bridge")
            }
            let suite = Interop(executable: URL(fileURLWithPath: args[1]))
            let base = try suite.profile(Request(op: "default"))
            let checks: [(String, (Profile) throws -> Void)] = [
                ("factory defaults", suite.defaults),
                ("rear layout and mappings", suite.rear),
                ("all physical keys and turbo", suite.mappings),
                ("Chinese profile and hardware preview", suite.customProfile),
                ("upstream fixture and host emulation", suite.upstream),
                ("UTF-16 names and lighting modes", suite.boundaries),
                ("macro capacity and timing", suite.macroCapacity),
                ("malformed input", suite.malformed),
            ]
            var failures = 0
            for (label, run) in checks {
                do {
                    try run(base)
                    print("PASS  \(label)")
                } catch {
                    failures += 1
                    print("FAIL  \(label)  \(error)")
                }
            }
            print("Swift ↔ Rust offline interop: \(checks.count - failures)/\(checks.count) passed")
            if failures > 0 { exit(1) }
        } catch {
            FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
            exit(1)
        }
    }

    private func rear(_ base:Profile) throws {
        let buttons=RearButton.layout
        try check(buttons.map(\.id)==["m1","m3","m4","m2"],"rear-view order")
        try check(buttons.map(\.position)==["右手外侧","右手内侧","左手内侧","左手外侧"],"rear-view handedness")
        var p=base
        for (source,target) in zip(buttons,["a","b","x","y"]) {
            p.setMapping(Mapping(physical:source.id,action:Action(type:"gamepad_button",button:target)))
        }
        let preview=try profile(Request(op:"preview",profile:p))
        for item in buttons {
            try check(preview.mapping(item.id)==p.mapping(item.id),"rear button mismatch")
        }
    }

    private func check(_ condition: Bool, _ reason: String, line: Int = #line) throws {
        if !condition { throw Failure("Interop.swift:\(line) \(reason)") }
    }

    private func send(_ request: Request) throws -> Response {
        guard ["default", "import", "export", "preview", "archive"].contains(request.op)
        else { throw Failure("not an offline operation") }
        return try Bridge.send(request, executable: executable)
    }

    private func profile(_ request: Request) throws -> Profile {
        guard let value = try send(request).profile else {
            throw Failure("missing \(request.op) profile")
        }
        return value
    }

    private func reject(_ request: Request, _ reason: String) throws {
        do {
            _ = try send(request)
        } catch let failure as Failure {
            // A crash, timeout or missing binary must not count as validation.
            if failure.message.isEmpty || failure.message.contains("通信组件") { throw failure }
            return
        }
        throw Failure("accepted invalid input: \(reason)")
    }

    private func roundTrip(_ original: Profile) throws {
        for format in ["json", "toml"] {
            guard let text = try send(Request(op: "export", profile: original, format: format)).text else {
                throw Failure("no \(format) text")
            }
            let result = try profile(Request(op: "import", text: text, format: format))
            try check(result == original, "\(format) round trip changed the Swift model")
            if format == "json" {
                let decoded = try JSONDecoder().decode(Profile.self, from: Data(text.utf8))
                try check(decoded == original, "direct JSON model mismatch")
            }
        }
    }

    private func defaults(_ base: Profile) throws {
        try check(base.schema_version == 1 && base.buttons.mappings.isEmpty, "factory profile")
        try check(base.sticks.left.circularity == "radial", "stick fields")
        try check(base.triggers.right.force_feedback?.mode == "normal", "trigger fields")
        let result = try send(Request(op: "preview", profile: base))
        try check(result.profile == base && result.changes == [] && result.count == 0,
                  "preview rewrote an unmodified slot")
        try check(result.warnings == [], "spurious default warnings")
        try roundTrip(base)
    }

    private func mappings(_ base: Profile) throws {
        var p = base
        try check(Set(keys).count == 24 && keys.count == 24, "physical key coverage")
        for (i, key) in keys.enumerated() {
            let target = keys[(i + 1) % keys.count]
            let action = Action(type: "gamepad_button", button: target)
            let turbo = i.isMultiple(of: 2) ? Turbo(rate_hz: 254, mode: "toggle") : Turbo(rate_hz: 1)
            p.setMapping(Mapping(physical: key, action: action, turbo: turbo))
        }
        let actual = try profile(Request(op: "preview", profile: p))
        for key in keys {
            try check(actual.mapping(key) == p.mapping(key), "lost remap or turbo on \(key)")
        }
        p.setMapping(Mapping(physical: "m4", action: Action(type: "default")))
        try check(p.buttons.mappings.count == 23 && p.mapping("m4").turbo == nil, "restore key")
        p.setMapping(Mapping(physical: "m4", action: Action(type: "disabled")))
        let disabled = try profile(Request(op: "preview", profile: p))
        try check(disabled.mapping("m4").action.type == "disabled", "lost disabled key")
        try roundTrip(p)
    }

    private func customProfile(_ base: Profile) throws {
        var p = base
        p.name = "黑武士·竞速"
        p.macros.definitions = [
            Definition(id: 1, name: "快速跳跃", trigger_mode: "hold_loop",
                       steps: [Step(type: "press", button: "b"), Step(type: "wait_ms", ms: 45),
                               Step(type: "release", button: "b")])
        ]
        p.setMapping(Mapping(physical: "c", action: Action(type: "macro", id: 1)))
        p.sticks.left.circularity = "square"
        p.sticks.left.inner_deadzone = 4
        p.sticks.left.outer_deadzone = 95
        p.sticks.left.curve = [Point(0, 0), Point(30, 20), Point(70, 80), Point(95, 100)]
        p.triggers.right.inner_deadzone = 10
        p.triggers.right.outer_deadzone = 90
        p.triggers.right.curve = [Point(0, 0), Point(20, 60), Point(75, 85), Point(100, 100)]
        p.gyro.output_mode = "right_stick"
        p.gyro.activation = Action(type: "toggle_button", button: "rt")
        p.gyro.sensitivity_x = 200
        p.gyro.sensitivity_y = 1
        p.gyro.racing_mode = true
        p.lighting = Profile.Lighting(mode: "breathing", color: RGB(r: 200, g: 30, b: 50),
                                      brightness: 75, speed: 60)
        p.rumble.trigger_left = 33
        p.rumble.grip_right = 12
        try roundTrip(p)
        let result = try send(Request(op: "preview", profile: p))
        guard let actual = result.profile, let def = actual.macros.definitions.first else {
            throw Failure("no decoded macro in preview")
        }
        try check((1...1340).contains(result.count ?? -1), "invalid count")
        try check(result.changes?.contains("buttons.mappings") == true, "missing changes")
        try check(result.warnings?.isEmpty == false, "missing timing warning")
        try check(actual.name == p.name && actual.buttons == p.buttons, "name or mapping changed")
        try check(actual.sticks == p.sticks && actual.triggers == p.triggers, "axis mismatch")
        try check(actual.gyro == p.gyro && actual.lighting == p.lighting && actual.rumble == p.rumble,
                  "gyro, lighting or rumble mismatch")
        var expected = p.macros.definitions[0]
        expected.steps[1].ms = 50 // Hardware uses 10 ms ticks. Macro names are local only.
        expected.name = def.name
        try check(def == expected, "macro did not use the expected tick rounding")
    }

    private func upstream(_ base: Profile) throws {
        let text = try String(contentsOfFile: "../examples/default-profile.toml", encoding: .utf8)
        let result = try send(Request(op: "import", text: text, format: "toml"))
        guard var p = result.profile else { throw Failure("upstream fixture did not parse") }
        try check(p.mapping("c").action.key == "F12" && p.mapping("z").action.id == 1,
                  "key or macro missing")
        try check(p.triggers.right.force_feedback?.resistance == 30, "lost Apex fields")
        try check(result.warnings?.isEmpty == false, "missing host emulation warning")
        try roundTrip(p)
        p.name = "已导入"
        try reject(Request(op: "preview", profile: p), "keyboard emulation")
        p.setMapping(Mapping(physical: "c", action: Action(type: "default")))
        let converted = try profile(Request(op: "preview", profile: p))
        try check(converted.triggers.right.force_feedback == base.triggers.right.force_feedback,
                  "APEX-only fields reached Vader hardware")
        p.gyro.output_mode = "mouse"
        try reject(Request(op: "preview", profile: p), "mouse emulation")
    }

    private func boundaries(_ base: Profile) throws {
        var p = base
        p.name = "一二三四五六七八🐧"
        try check(p.name.utf16.count == 10, "invalid UTF-16 fixture")
        for mode in ["off", "static", "breathing", "rainbow", "reactive"] {
            p.lighting.mode = mode
            let result = try profile(Request(op: "preview", profile: p))
            try check(result.name == p.name && result.lighting.mode == mode, "mode \(mode)")
        }
        p.name += "九"
        try reject(Request(op: "preview", profile: p), "11 UTF-16 units")
        p.name = " 前导空格"
        try reject(Request(op: "preview", profile: p), "padded name")
        p.name = "坏\u{0000}名"
        try reject(Request(op: "preview", profile: p), "null in name")
    }

    private func macroCapacity(_ base: Profile) throws {
        let tap = [Step(type: "press", button: "a"), Step(type: "release", button: "a")]
        var p = base
        for i in 1...5 {
            // Four short macros plus one of 120 actions exactly fill the 538-byte block.
            let steps = Array(Array(repeating: tap, count: i == 5 ? 60 : 1).joined())
            p.macros.definitions.append(Definition(id: i, name: "宏 \(i)", trigger_mode: "once", steps: steps))
            p.setMapping(Mapping(physical: keys[i - 1], action: Action(type: "macro", id: i)))
        }
        let actual = try profile(Request(op: "preview", profile: p))
        try check(actual.macros.definitions.map(\.steps) == p.macros.definitions.map(\.steps),
                  "maximal macro payload was truncated")
        try roundTrip(p)
        var invalid = p
        invalid.macros.definitions[4].steps.append(tap[0])
        try reject(Request(op: "preview", profile: invalid), "129 actions")
        invalid = p
        invalid.setMapping(Mapping(physical: "a", action: Action(type: "macro", id: 1)))
        try reject(Request(op: "preview", profile: invalid), "duplicate macro trigger")
        p.macros.definitions[0].steps.append(Step(type: "wait_ms", ms: 100))
        try reject(Request(op: "preview", profile: p), "trailing delay")
    }

    private func malformed(_ base: Profile) throws {
        try reject(Request(op: "import", text: "{", format: "json"), "truncated JSON")
        try reject(Request(op: "import", text: "name = ]", format: "toml"), "broken TOML")
        try reject(Request(op: "import", text: #"{"schema_version":1,"name":"x","typo":1}"#,
                           format: "json"), "unexpected key")
        try reject(Request(op: "archive", text: "{}"), "empty archive")
        try reject(Request(op: "preview", baseline: [1, 3, 84], profile: base), "short baseline")
        try reject(Request(op: "preview", baseline: Array(repeating: 255, count: 1340), profile: base),
                   "bad header")
        try reject(Request(op: "preview", slot: 5, profile: base), "slot out of range")
        var p = base
        p.sticks.right.inner_deadzone = 51
        try reject(Request(op: "preview", profile: p), "stick outside range")
        p = base
        p.triggers.left.curve = [Point(0, 0), Point(75, 90), Point(76, 80), Point(100, 100)]
        try reject(Request(op: "preview", profile: p), "descending Y curve")
        p = base
        p.lighting.color.g = -1
        try reject(Request(op: "preview", profile: p), "negative RGB component")
        p = base
        p.setMapping(Mapping(physical: "m1", action: Action(type: "default"), turbo: Turbo(rate_hz: 255)))
        try reject(Request(op: "preview", profile: p), "turbo over 254")
    }
}
