import SwiftUI

// The hardware stores the trigger key both in the mapping table and in
// each macro header. Keep a one-to-one relationship in the editable profile.
extension Profile {
  var macroActionCount: Int {
    macros.definitions.reduce(0) { count, def in
      count + def.steps.filter { $0.type != "wait_ms" }.count
    }
  }

  func macroKey(_ id: Int) -> String {
    buttons.mappings.first { $0.action.type == "macro" && $0.action.id == id }?.physical ?? ""
  }

  func canBindMacro(_ id: Int, to key: String) -> Bool {
    if key.isEmpty { return true }
    guard keys.contains(key) else { return false }
    let m = mapping(key)
    return (m.action.type == "macro" && m.action.id == id)
      || (m.action.type == "default" && m.turbo?.enabled != true)
  }

  mutating func bindMacro(_ id: Int, to key: String) {
    guard macros.definitions.contains(where: { $0.id == id }),
      canBindMacro(id, to: key)
    else { return }
    buttons.mappings.removeAll { $0.action.type == "macro" && $0.action.id == id }
    if !key.isEmpty {
      setMapping(Mapping(physical: key, action: Action(type: "macro", id: id)))
    }
  }

  mutating func removeMacro(_ def: Definition) {
    guard macros.definitions.contains(def) else { return }
    bindMacro(def.id, to: "")
    macros.definitions.removeAll { $0.id == def.id }
  }

  mutating func addMacro() -> Int? {
    guard macros.definitions.count < 5, macroActionCount < 128,
      let id = (1...5).first(where: { n in !macros.definitions.contains { $0.id == n } })
    else { return nil }
    var tap = [Step(type: "press", button: "a")]
    if macroActionCount < 127 {
      tap += [Step(type: "wait_ms", ms: 50), Step(type: "release", button: "a")]
    }
    macros.definitions.append(Definition(id: id, name: "宏 \(id)", trigger_mode: "once", steps: tap))
    return id
  }
}

struct MacrosPage: View {
  @Binding var profile: Profile
  @State private var selection: Int?
  @State private var pendingDeletion: Definition?

  private var selected: Definition? {
    let list = profile.macros.definitions
    return list.first { $0.id == selection } ?? list.first
  }

  private var canAdd: Bool {
    profile.macros.definitions.count < 5 && profile.macroActionCount < 128
  }

  private func create() {
    if let id = profile.addMacro() { selection = id }
  }

  // Resolve the ID on every access. Old text-field callbacks can outlive a
  // deletion, a slot change or a reorder of the underlying list.
  private func binding(_ def: Definition) -> Binding<Definition> {
    Binding(
      get: {
        profile.macros.definitions.first { $0.id == def.id } ?? def
      },
      set: { update in
        guard update.id == def.id,
          let i = profile.macros.definitions.firstIndex(where: { $0.id == def.id })
        else { return }
        profile.macros.definitions[i] = update
      })
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 14) {
      HStack(spacing: 18) {
        capacity("宏", profile.macros.definitions.count, 5)
        Divider().frame(height: 20)
        capacity("按键动作", profile.macroActionCount, 128)
        Spacer()
        if selected != nil {
          Button(action: create) { Label("新建宏", systemImage: "plus") }
            .buttonStyle(CapsuleButton(primary: true, small: true))
            .disabled(!canAdd)
            .help("每个配置槽最多 5 个宏。仅剩 1 个动作时，新建宏只含按下动作。")
        }
      }
      if let def = selected {
        Panel("", "") {
          macroTabs(def)
          settings(def)
        }
        SequenceEditor(definition: binding(def), actionCount: profile.macroActionCount)
          .id(def.id)
        Text("名称仅保存在导出文件中。每个宏最长 655,350 毫秒，写入时动作时间点按 10 毫秒取整。移动或删除动作时，动作前的等待随之调整。")
          .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
      } else {
        emptyState
      }
    }
    .alert(
      "删除这个宏？",
      isPresented: Binding(
        get: { pendingDeletion != nil },
        set: { if !$0 { pendingDeletion = nil } }
      ), presenting: pendingDeletion
    ) { def in
      Button("取消", role: .cancel) {}
      Button("删除", role: .destructive) {
        profile.removeMacro(def)
        selection = nil
      }
    } message: { def in
      Text("将删除「\(def.name)」及其全部步骤。对应的触发键将恢复默认功能。")
    }
  }

  private func capacity(_ title: String, _ used: Int, _ total: Int) -> some View {
    HStack(spacing: 8) {
      Text(title).foregroundStyle(.secondary)
      Text("\(used) / \(total)").fontWeight(.semibold).monospacedDigit()
      if total == 128 {
        ProgressView(value: Double(min(used, total)), total: Double(total))
          .tint(used >= total ? .orange : Color.ice).frame(width: 96)
      }
    }
  }

  private var emptyState: some View {
    Panel("", "") {
      VStack(spacing: 18) {
        HStack(spacing: 12) {
          example("arrow.down.circle.fill", "按下 A")
          Image(systemName: "chevron.right").foregroundStyle(.secondary)
          example("timer", "等待 50 毫秒")
          Image(systemName: "chevron.right").foregroundStyle(.secondary)
          example("arrow.up.circle", "松开 A")
        }
        VStack(spacing: 8) {
          Text("用一个按键执行一组操作").font(.system(size: 18, weight: .semibold))
          Text("从一次轻按 A 开始，编辑按键和间隔，再指定触发键。")
            .foregroundStyle(.secondary)
        }
        Button(action: create) { Label("新建第一个宏", systemImage: "plus") }
          .buttonStyle(CapsuleButton(primary: true))
      }
      .frame(maxWidth: .infinity).padding(.vertical, 30)
    }
  }

  private func example(_ symbol: String, _ text: String) -> some View {
    Label(text, systemImage: symbol)
      .fontWeight(.medium).foregroundStyle(Color.ice)
      .padding(.horizontal, 16).frame(height: 42)
      .background(Color.ice.opacity(0.08), in: RoundedRectangle(cornerRadius: 10))
  }

  private func macroTabs(_ def: Definition) -> some View {
    HStack(spacing: 8) {
      ForEach(profile.macros.definitions) { item in
        let current = item.id == def.id
        Button {
          selection = item.id
        } label: {
          Text(item.name.isEmpty ? "宏 \(item.id)" : item.name)
            .fontWeight(.medium).lineLimit(1).truncationMode(.middle)
            .frame(minWidth: 50, maxWidth: 100).padding(.horizontal, 8).frame(height: 29)
            .foregroundStyle(current ? Color.ice : .secondary)
            .background(
              current ? Color.ice.opacity(0.13) : Color.white.opacity(0.04),
              in: RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.plain).help(item.name)
        .accessibilityAddTraits(current ? .isSelected : [])
      }
      Spacer(minLength: 0)
      Button {
        pendingDeletion = def
      } label: {
        Image(systemName: "trash").frame(width: 28, height: 28)
      }
      .buttonStyle(.plain).foregroundStyle(.secondary).help("删除当前宏")
      .accessibilityLabel("删除当前宏")
    }
  }

  private func settings(_ def: Definition) -> some View {
    HStack(alignment: .top, spacing: 18) {
      VStack(alignment: .leading, spacing: 6) {
        Text("本地名称").foregroundStyle(.secondary)
        TextField("宏 \(def.id)", text: binding(def).name)
          .textFieldStyle(.roundedBorder).accessibilityLabel("宏名称")
      }
      VStack(alignment: .leading, spacing: 6) {
        Text("触发键").foregroundStyle(.secondary)
        Picker(
          "触发键",
          selection: Binding(
            get: { profile.macroKey(def.id) },
            set: { profile.bindMacro(def.id, to: $0) }
          )
        ) {
          Text("未分配").tag("")
          Divider()
          ForEach(keys, id: \.self) { key in
            let free = profile.canBindMacro(def.id, to: key)
            Text(free ? keyName(key) : "\(keyName(key)) · 已占用")
              .tag(key).disabled(!free)
          }
        }
        .labelsHidden().frame(maxWidth: .infinity)
        .help("每个宏只能绑定一个按键。要使用已占用的按键，请先在按键映射中恢复默认。")
      }
      .frame(width: 146)
      VStack(alignment: .leading, spacing: 6) {
        Text("执行方式").foregroundStyle(.secondary)
        Picker("执行方式", selection: binding(def).trigger_mode) {
          Text("执行一次").tag("once")
          Text("按住循环").tag("hold_loop")
          Text("切换循环").tag("toggle_loop")
        }
        .pickerStyle(.segmented).labelsHidden()
        .help("切换循环时，按一次开始，再按一次停止。")
      }
      .frame(width: 282)
    }.id(def.id)
  }
}

// Delays are stored as timestamps of the following event. Keep the delays and
// their action together so moving/deleting the last row never strands a wait.
// Preserve consecutive imported waits verbatim unless their duration is edited.
struct TimedAction: Equatable {
  static let maxDuration = 655_350
  var waits: [Step]
  var action: Step

  var delay: Int {
    get { waits.reduce(0) { $0 + ($1.ms ?? 0) } }
    set {
      var remaining = min(max(0, newValue), Self.maxDuration)
      waits = []
      while remaining > 0 {
        let ms = min(60_000, remaining)
        waits.append(Step(type: "wait_ms", ms: ms))
        remaining -= ms
      }
    }
  }

  static func unpack(_ steps: [Step]) -> [TimedAction] {
    var result = [TimedAction]()
    var waits = [Step]()
    for step in steps {
      if step.type == "wait_ms" {
        waits.append(step)
      } else {
        result.append(TimedAction(waits: waits, action: step))
        waits = []
      }
    }
    return result
  }

  static func pack(_ rows: [TimedAction]) -> [Step] {
    rows.flatMap { $0.waits + [$0.action] }
  }
}

private struct SequenceEditor: View {
  @Binding var definition: Definition
  let actionCount: Int

  private var rows: [TimedAction] { TimedAction.unpack(definition.steps) }
  private var total: Int { definition.steps.reduce(0) { $0 + ($1.ms ?? 0) } }
  private var openKeys: [String] {
    var held = [String]()
    for step in definition.steps {
      guard let key = step.button else { continue }
      held.removeAll { $0 == key }
      if step.type == "press" { held.append(key) }
    }
    return held
  }

  private func update(_ change: (inout [TimedAction]) -> Void) {
    var items = rows
    let originalCount = items.count
    change(&items)
    guard !items.isEmpty, actionCount + items.count - originalCount <= 128,
      items.reduce(0, { $0 + $1.delay }) <= TimedAction.maxDuration
    else { return }
    definition.steps = TimedAction.pack(items)
  }

  // Bindings may outlive a row when the slot is reloaded or an item removed.
  private func field<T>(_ i: Int, _ path: WritableKeyPath<TimedAction, T>, fallback: T) -> Binding<
    T
  > {
    Binding(
      get: {
        let items = rows
        return items.indices.contains(i) ? items[i][keyPath: path] : fallback
      },
      set: { newValue in
        update { items in
          guard items.indices.contains(i) else { return }
          items[i][keyPath: path] = newValue
        }
      })
  }

  private func insert(_ i: Int, key: String, type: String) {
    update { items in
      guard (0...items.count).contains(i) else { return }
      var row = TimedAction(waits: [], action: Step(type: type, button: key))
      row.delay = min(type == "press" ? 0 : 50, TimedAction.maxDuration - total)
      items.insert(row, at: i)
    }
  }

  private func move(_ i: Int, by offset: Int) {
    update {
      if $0.indices.contains(i), $0.indices.contains(i + offset) { $0.swapAt(i, i + offset) }
    }
  }

  var body: some View {
    let items = rows
    let held = openKeys
    Panel("", "") {
      HStack(spacing: 10) {
        Image(systemName: "list.number").foregroundStyle(Color.ice)
        Text("动作序列").font(.system(size: 15, weight: .semibold))
        Text("\(items.count) 个动作 · \(total) ms").foregroundStyle(.secondary)
          .monospacedDigit()
        Spacer()
        Button {
          insert(items.count, key: "a", type: "press")
        } label: {
          Label("按下", systemImage: "plus")
        }
        .buttonStyle(CapsuleButton(small: true)).disabled(actionCount >= 128)
        Button {
          insert(items.count, key: held.last ?? "a", type: "release")
        } label: {
          Label("松开", systemImage: "plus")
        }
        .buttonStyle(CapsuleButton(small: true)).disabled(actionCount >= 128)
        .help("默认松开最近按下的键")
      }
      if !held.isEmpty {
        Label(
          "结束时仍按住 " + held.map(keyName).joined(separator: "、") + "，如需松开请添加动作。",
          systemImage: "exclamationmark.triangle"
        )
        .foregroundStyle(.orange).font(.callout).fixedSize(horizontal: false, vertical: true)
      }
      HStack(spacing: 10) {
        Text("#").frame(width: 32)
        Text("动作").frame(width: 110)
        Text("按键").frame(width: 119)
        Text("动作前等待 (ms)").frame(width: 113)
        Text("时间点 (ms)").frame(width: 96, alignment: .trailing)
        Spacer(minLength: 0)
        Text("编辑").frame(width: 112)
      }.foregroundStyle(.secondary).font(.caption)
      LazyVStack(spacing: 4) {
        ForEach(items.indices, id: \.self) { i in
          let item = items[i]
          let elapsed = items.prefix(i + 1).reduce(0) { $0 + $1.delay }
          row(i, item, elapsed: elapsed, count: items.count)
        }
      }
    }
  }

  private func row(_ i: Int, _ item: TimedAction, elapsed: Int, count: Int) -> some View {
    let key = item.action.button ?? "a"
    let maxWait = max(0, TimedAction.maxDuration - total + item.delay)
    return HStack(spacing: 10) {
      Text("\(i + 1)").monospacedDigit().font(.callout).foregroundStyle(.secondary).frame(width: 32)
      Picker("动作", selection: field(i, \.action.type, fallback: item.action.type)) {
        Text("按下").tag("press")
        Text("松开").tag("release")
      }.pickerStyle(.segmented).labelsHidden().frame(width: 110)
      Picker("按键", selection: field(i, \.action.button, fallback: Optional(key))) {
        ForEach(keys, id: \.self) { key in Text(keyName(key)).tag(Optional(key)) }
      }.labelsHidden().frame(width: 119)
      HStack(spacing: 6) {
        let raw = field(i, \.delay, fallback: item.delay)
        let delay = Binding<Int>(
          get: { raw.wrappedValue },
          set: { value in
            raw.wrappedValue = min(max(0, value), maxWait)
          })
        TextField("毫秒", value: delay, format: .number.grouping(.never))
          .monospacedDigit().multilineTextAlignment(.trailing)
          .textFieldStyle(.roundedBorder)
          .accessibilityLabel("动作 \(i + 1) 前等待的毫秒数")
          .help("可设 0 至 \(maxWait) 毫秒。时间点写入时按 10 毫秒取整。")
        Stepper("调整等待", value: delay, in: 0...maxWait, step: 10).labelsHidden().controlSize(.small)
      }.frame(width: 113)
      Text("\(elapsed)").monospacedDigit().foregroundStyle(Color.ice)
        .frame(width: 96, alignment: .trailing)
      Spacer(minLength: 0)
      HStack(spacing: 0) {
        icon("chevron.up", "上移") { move(i, by: -1) }.disabled(i == 0)
        icon("chevron.down", "下移") { move(i, by: 1) }.disabled(i + 1 == count)
        icon("plus.circle", "在下方插入动作") {
          insert(i + 1, key: key, type: item.action.type == "press" ? "release" : "press")
        }.disabled(actionCount >= 128)
        icon("minus.circle", "删除动作及其等待") {
          update { if $0.indices.contains(i) { $0.remove(at: i) } }
        }.disabled(count <= 1)
      }
    }
    .frame(height: 38)
    .background(
      i.isMultiple(of: 2) ? Color.white.opacity(0.034) : Color.clear,
      in: RoundedRectangle(cornerRadius: 7))
  }

  private func icon(_ name: String, _ hint: String, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Image(systemName: name).frame(width: 28, height: 28).contentShape(Rectangle())
    }
    .buttonStyle(.plain).help(hint).accessibilityLabel(hint)
  }
}
