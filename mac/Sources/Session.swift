import AppKit
import SwiftUI
import UniformTypeIdentifiers

enum Tab: String, CaseIterable, Identifiable {
  case monitor = "输入测试"
  case buttons = "按键映射"
  case sticks = "摇杆"
  case triggers = "扳机"
  case gyro = "体感"
  case macros = "硬件宏"
  case lights = "灯光与振动"
  case general = "全局设置"
  case files = "备份与恢复"
  var id: String { rawValue }
  var icon: String {
    switch self {
    case .monitor: return "waveform.path.ecg"
    case .buttons: return "gamecontroller"
    case .sticks: return "move.3d"
    case .triggers: return "l2.button.roundedtop.horizontal"
    case .gyro: return "gyroscope"
    case .macros: return "waveform.path"
    case .lights: return "lightbulb"
    case .general: return "slider.horizontal.3"
    case .files: return "clock.arrow.circlepath"
    }
  }
}
struct Failure: LocalizedError {
  let message: String
  var errorDescription: String? { message }
  init(_ s: String) { message = s }
}
enum Bridge {
  // Processes do one job each. A lost USB connection cannot poison later requests.
  static func send(_ request: Request, executable: URL? = nil) throws -> Response {
    let input = try JSONEncoder().encode(request)
    guard input.count <= 1_048_576 else { throw Failure("请求过大，请检查文件和宏的大小。") }
    guard let executable = executable ?? Bundle.main.url(forAuxiliaryExecutable: "penguin-bridge")
    else { throw Failure("找不到内置通信组件。请重新解压完整应用。") }
    let task = Process()
    let to = Pipe()
    let from = Pipe()
    task.executableURL = executable
    task.standardInput = to
    task.standardOutput = from
    task.standardError = FileHandle.nullDevice
    try task.run()
    let seconds: Double =
      request.op == "apply" ? 780 : (["global", "backup"].contains(request.op) ? 240 : 90)
    let timeout = DispatchWorkItem { if task.isRunning { task.terminate() } }
    DispatchQueue.global().asyncAfter(deadline: .now() + seconds, execute: timeout)
    defer { timeout.cancel() }
    try to.fileHandleForWriting.write(contentsOf: input)
    try to.fileHandleForWriting.close()
    let out = try from.fileHandleForReading.readToEnd() ?? Data()
    task.waitUntilExit()
    guard task.terminationStatus == 0 else { throw Failure("通信组件超时或异常退出。请重新连接，读取手柄确认当前内容。") }
    let response = try JSONDecoder().decode(Response.self, from: out)
    if let e = response.error {
      if e.contains("[USB_CAPTURE_REQUIRED]") { throw USBInUse() }
      throw Failure(e)
    }
    return response
  }
  struct USBInUse: Error {}
  static func authorized(_ request: Request) throws -> Response {
    let changes = ["apply", "switch", "global"].contains(request.op)
    guard changes || ["connect", "read", "backup"].contains(request.op),
      let script = Bundle.main.url(forResource: "USB", withExtension: "applescript"),
      let helper = Bundle.main.url(forAuxiliaryExecutable: "penguin-bridge")
    else {
      throw Failure("未找到 USB 授权组件。")
    }
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(
      UUID().uuidString, isDirectory: true)
    try FileManager.default.createDirectory(
      at: root, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    defer { try? FileManager.default.removeItem(at: root) }
    let path = root.appendingPathComponent("request.json")
    let data = try JSONEncoder().encode(request)
    guard
      FileManager.default.createFile(
        atPath: path.path, contents: data, attributes: [.posixPermissions: 0o600])
    else { throw Failure("无法建立授权请求。") }
    let task = Process()
    task.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
    task.arguments = [script.path, helper.path, changes ? "--usb-change" : "--usb-read", path.path]
    func logFile(_ name: String) throws -> FileHandle {
      let u = root.appendingPathComponent(name)
      guard
        FileManager.default.createFile(
          atPath: u.path, contents: nil, attributes: [.posixPermissions: 0o600])
      else { throw Failure("无法准备 USB 通信文件。") }
      return try FileHandle(forWritingTo: u)
    }
    let out = try logFile("out")
    let err = try logFile("err")
    defer {
      try? out.close()
      try? err.close()
    }
    task.standardOutput = out
    task.standardError = err
    try task.run()
    let reply = root.appendingPathComponent("reply.json")
    let deadline = ProcessInfo.processInfo.systemUptime + 960
    // The driver may already be back in use while the OS is still
    // dismissing the authorization session. Receive the atomic reply.
    while task.isRunning && !FileManager.default.fileExists(atPath: reply.path) {
      if ProcessInfo.processInfo.systemUptime > deadline {
        task.terminate()
        throw Failure("授权操作超时。请重新读取以确认手柄状态。")
      }
      Thread.sleep(forTimeInterval: 0.12)
    }
    let output: Data
    if FileManager.default.fileExists(atPath: reply.path) {
      output = try Data(contentsOf: reply)
    } else {
      guard task.terminationStatus == 0 else {
        let reason =
          (try? String(contentsOf: root.appendingPathComponent("err"), encoding: .utf8)) ?? ""
        throw Failure(
          reason.contains("-128") ? "已取消本次 USB 授权。" : "未能临时访问 USB 设备。" + String(reason.prefix(450)))
      }
      output = try Data(contentsOf: root.appendingPathComponent("out"))
    }
    let result = try JSONDecoder().decode(Response.self, from: output)
    guard result.error != nil || result.backup != nil || result.info != nil || result.global != nil
    else { throw Failure("未收到设备操作结果，请重新读取。") }
    if let e = result.error { throw Failure(e) }
    return result
  }
}

@MainActor final class Session: ObservableObject {
  @Published var tab: Tab = .buttons
  @Published var profile: Profile
  @Published private(set) var original: Profile
  @Published var global: Global?
  @Published private(set) var initialGlobal: Global?
  @Published var slot = 1
  @Published var device: Device?
  @Published var busy: String?
  @Published var status = "离线编辑中，可导入配置或连接手柄。"
  @Published var problem = false
  @Published var stale = false
  @Published var importedName: String?
  @Published var lastBackup: URL?
  private(set) var baseline: [Int]?
  private var identity: String?
  private var exported: Profile?
  var edited: Bool { profile != original }
  var globalEdited: Bool { global != initialGlobal }
  var unsaved: Bool { (edited && profile != exported) || globalEdited }
  var online: Bool { !stale && device != nil && baseline != nil && identity != nil }
  let factory: Profile
  static let backups = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(
    "Library/Application Support/Space Penguin/Backups", isDirectory: true)
  init(profile: Profile) {
    factory = profile
    self.profile = profile
    original = profile
  }
  func alert(_ title: String, _ message: String, actions: [String] = ["好"], warning: Bool = false)
    -> Int
  {
    let a = NSAlert()
    a.messageText = title
    a.informativeText = message
    a.alertStyle = warning ? .warning : .informational
    actions.forEach { a.addButton(withTitle: $0) }
    if actions.count > 1 {
      a.buttons[actions.first == "取消" ? 0 : actions.count - 1].keyEquivalent = "\u{1b}"
    }
    return a.runModal().rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
  }
  func report(_ title: String, _ message: String) {
    status = title
    problem = true
    _ = alert(title, message, warning: true)
  }
  func notify(_ text: String) {
    status = text
    problem = false
  }
  func mayDiscard(_ title: String, includingGlobal: Bool = false) -> Bool {
    if !(edited && exported != profile) && !(includingGlobal && globalEdited) { return true }
    return alert(title, "未导出或未写入的改动将丢失。", actions: ["放弃改动", "取消"], warning: true) == 0
  }
  func mayClose() -> Bool {
    if busy != nil {
      NSSound.beep()
      return false
    }
    return mayDiscard("退出 Space Penguin？", includingGlobal: true)
  }
  func run(
    _ label: String, _ req: Request, authorized: Bool = false,
    completion: @escaping (Response) -> Void
  ) {
    guard busy == nil else { return }
    busy = label
    problem = false
    DispatchQueue.global(qos: .userInitiated).async {
      let result = Result { try authorized ? Bridge.authorized(req) : Bridge.send(req) }
      DispatchQueue.main.async { [self] in
        busy = nil
        switch result {
        case .success(let r): completion(r)
        case .failure(let e):
          if e is Bridge.USBInUse && !authorized {
            if alert(
              "临时访问飞智 USB 设备？",
              "Xbox 驱动正占用配置接口。授权后，应用会暂时接管这个设备，操作结束后交还 macOS。期间游戏输入会短暂停止，不会安装驱动。也可以取消并尝试有线 DInput。",
              actions: ["继续授权", "取消"]) == 0
            {
              run(label, req, authorized: true, completion: completion)
            } else {
              notify("已取消 USB 授权。")
            }
            return
          }
          let changed = ["apply", "global", "switch"].contains(req.op)
          if changed || ["read", "connect", "backup"].contains(req.op) { stale = device != nil }
          let hint = changed ? "\n\n操作未确认完成。请保留编辑内容，重新连接后先读取核对。写入前的备份可在「备份与恢复」中查看。" : ""
          let plug =
            ["connect", "read", "backup"].contains(req.op)
            ? "\n\n请优先使用 USB 有线 DInput 模式。如果系统驱动占用了 XInput 接口，请关闭其他配置器后换用 DInput。" : ""
          report(label + "失败", e.localizedDescription + hint + plug)
        }
      }
    }
  }
  func warn(_ r: Response) {
    if let w = r.warnings, !w.isEmpty { _ = alert("配置提示", w.joined(separator: "\n")) }
  }
  func request(_ op: String) -> Request { Request(op: op, slot: slot, identity: identity) }
  func connect(_ target: Int? = nil) {
    var keep = false
    if edited || importedName != nil || stale {
      let choice = alert(
        "读取手柄配置", "你可以保留当前编辑内容，稍后对比它与目标配置槽的差异。", actions: ["保留当前编辑", "载入手柄配置", "取消"])
      guard choice == 0 || choice == 1 else { return }
      keep = choice == 0
    }
    if globalEdited
      && alert("重新读取全局设置？", "未保存的全局设置将丢失。", actions: ["继续", "取消"], warning: true) != 0
    {
      return
    }
    let req = Request(
      op: target == nil ? "connect" : "read", slot: target, identity: target == nil ? nil : identity
    )
    run("读取手柄", req) { [self] r in
      guard let i = r.info, let p = r.profile, let n = r.slot, let b = r.baseline,
        let uid = r.identity
      else { return report("读取失败", "返回数据不完整。") }
      stale = false
      identity = uid
      baseline = b
      device = i
      slot = n
      original = p
      initialGlobal = r.global
      global = r.global
      if !keep {
        profile = p
        exported = nil
        importedName = nil
      }
      notify(keep ? "已读取配置 \(n)，保留当前编辑内容。" : "已载入手柄配置 \(n) · \(p.name)")
      warn(r)
    }
  }
  func disconnect() {
    if globalEdited
      && alert("断开连接？", "全局设置的改动将丢失，配置槽内容将保留在编辑器。", actions: ["断开", "取消"], warning: true) != 0
    {
      return
    }
    stale = false
    device = nil
    baseline = nil
    identity = nil
    initialGlobal = nil
    global = nil
    importedName = importedName ?? "配置 \(slot)"
    original = factory
    notify("已切换至离线编辑，当前内容保留。")
  }
  func confirm(_ title: String, _ message: String, _ button: String) -> Bool {
    let wireless = device?.wireless == true
    let warning = wireless ? "\n\n正在使用 2.4 GHz 接收器。无线保存可能导致接收器重启，建议使用数据线。授权仅限本次操作。" : ""
    return alert(
      title, message + warning, actions: ["取消", wireless ? "允许本次无线操作" : button], warning: true) == 1
  }
  func changeSlot() {
    guard online, slot != device?.active_slot,
      confirm("启用配置 \(slot)？", "切换手柄正在使用的配置槽。编辑中的改动不会随之写入。", "启用")
    else { return }
    var q = request("switch")
    q.wireless = device?.wireless
    run("切换配置", q) { [self] r in
      device = r.info
      notify("手柄已切换到配置 \(slot)。")
    }
  }
  func preview(restore: String? = nil) {
    if stale { return report("请先重新读取", "上一次操作没有完成，重新连接后可以保留当前编辑内容。") }
    var q = request("preview")
    q.profile = restore == nil ? profile : nil
    q.baseline = baseline
    q.restore = restore
    run("检查配置", q) { [self] r in
      let n = r.count ?? 0
      let names = [
        "name": "配置名称", "buttons": "按键映射", "sticks": "摇杆", "triggers": "扳机", "gyro": "体感",
        "lighting": "灯光", "rumble": "振动", "macros": "硬件宏",
      ]
      let sections = Set((r.changes ?? []).map { String($0.split(separator: ".").first ?? "") })
        .sorted().map { names[$0] ?? $0 }
      let detail =
        sections.isEmpty
        ? (n == 0 ? "配置内容一致。" : "包含原始数据变更。") : "涉及" + sections.joined(separator: "、") + "。"
      let tips = (r.warnings ?? []).joined(separator: "\n")
      guard online else {
        notify("离线检查通过 · 相对默认配置变化 \(n) 字节")
        _ = alert("配置检查通过", "与默认模板对比，\(n) 字节不同。\(detail)\n\n尚未连接手柄，未执行写入。\n" + tips)
        return
      }
      guard n > 0 else {
        notify("配置槽 \(slot) 无需写入。")
        _ = alert("没有需要写入的字节", "板载数据与上次读取一致。宏名称等本地信息可通过导出保存。\n" + tips)
        return
      }
      let isRestore = restore != nil
      let summary =
        "\(original.name)  →  \(r.profile?.name ?? profile.name)\n\(n) 字节不同，\(detail)\n\n将先备份原始数据，再写入并读回核对。操作期间请勿拔线、切换模式或关闭手柄。\n"
        + tips
      guard
        confirm(
          isRestore ? "从备份恢复配置 \(slot)？" : "写入手柄配置 \(slot)？", summary, isRestore ? "恢复" : "写入")
      else { return }
      var apply = q
      apply.op = "apply"
      apply.wireless = device?.wireless
      run("写入并核对配置", apply) { [self] result in
        guard let p = result.profile, let data = result.baseline else {
          return report("验证失败", "没有收到完整的读回数据。")
        }
        original = p
        profile = p
        baseline = data
        device = result.info
        importedName = nil
        exported = nil
        lastBackup = result.backup.map { URL(fileURLWithPath: $0) }
        notify("配置 \(slot) 已写入并通过读回校验。原配置已备份。")
      }
    }
  }
  func saveGlobal() {
    guard online, globalEdited, confirm("保存手柄全局设置？", "所有配置槽共用这些设置。应用将先备份原设置，再写入并读回核对。", "保存") else {
      return
    }
    var q = request("global")
    q.global = global
    q.original = initialGlobal
    q.wireless = device?.wireless
    run("保存全局设置", q) { [self] r in
      initialGlobal = r.global
      global = r.global
      lastBackup = r.backup.map { URL(fileURLWithPath: $0) }
      notify("全局设置已保存并通过读回校验。")
    }
  }
  func backUp() {
    guard online else { return }
    run("备份四个配置槽", request("backup")) { [self] r in
      lastBackup = r.backup.map { URL(fileURLWithPath: $0) }
      notify("四个配置槽已全部备份。")
      if let u = lastBackup { NSWorkspace.shared.activateFileViewerSelecting([u]) }
    }
  }
  func folder() {
    do {
      try FileManager.default.createDirectory(at: Self.backups, withIntermediateDirectories: true)
      NSWorkspace.shared.open(Self.backups)
    } catch { report("无法打开备份目录", error.localizedDescription) }
  }
  func loadFile(backup: Bool = false) {
    let panel = NSOpenPanel()
    panel.title = backup ? "打开手柄备份" : "导入配置"
    panel.allowedContentTypes =
      backup
      ? [UTType(filenameExtension: "spbackup") ?? .data]
      : [
        .json, UTType(filenameExtension: "toml") ?? .plainText,
        UTType(filenameExtension: "bin") ?? .data,
      ]
    if backup { panel.directoryURL = Self.backups }
    guard panel.runModal() == .OK, let url = panel.url else { return }
    open(url)
  }
  func open(_ url: URL) {
    guard busy == nil else { return }
    let ext = url.pathExtension.lowercased()
    let backup = ext == "spbackup"
    guard ["bin", "spbackup", "toml", "json"].contains(ext) else {
      return report("不支持的文件", "请选择 TOML、JSON、BIN 或 SPBACKUP。")
    }
    do {
      let h = try FileHandle(forReadingFrom: url)
      defer { try? h.close() }
      let data = try h.read(upToCount: 524289) ?? Data()
      if ext == "bin" && data.count != 1340 { throw Failure("上游原始配置需完整的 840 字节配置和 500 字节灯光数据。") }
      guard data.count <= 524288, let text = ext == "bin" ? "" : String(data: data, encoding: .utf8)
      else { throw Failure("仅支持不超过 512 KB 的 UTF-8 文件。") }
      let req =
        ext == "bin"
        ? Request(op: "binary", baseline: data.map { Int($0) })
        : Request(op: backup ? "archive" : "import", text: text, format: ext)
      run("打开文件", req) { [self] r in
        if let global = r.global {
          guard online, identity == r.identity, initialGlobal != nil else {
            let summary =
              "回报率  \(global.polling_rate_hz) Hz     摇杆精度  \(global.stick_resolution_bits) 位\n自动休眠  \(global.sleep_timeout_min) 分钟     扳机防抖  \(global.trigger_anti_jitter ? "开":"关")\n摇杆校正  \(global.stick_auto_correct ? "开":"关")     回弹抑制  \(global.stick_rebounce_algorithm ? "开":"关")"
            _ = alert("全局设置备份 · 只读", summary + "\n\n恢复时请先连接备份时的手柄，并使用相同固件和连接方式。")
            return
          }
          guard !globalEdited || alert("载入全局备份？", "未保存的全局改动将被覆盖。", actions: ["载入", "取消"]) == 0
          else { return }
          self.global = global
          tab = .general
          notify("全局备份已载入，请核对后保存。")
          return
        }
        guard let p = r.profile else { return report("导入失败", "文件没有有效配置。") }
        if backup && online && identity == r.identity && slot == r.slot {
          let choice = alert(
            "打开配置 \(slot) 的备份", "载入编辑器会导入可编辑字段。完整恢复还会还原保留字段和灯珠数据，写入前将再次确认。",
            actions: ["载入编辑器", "预览完整恢复", "取消"])
          if choice == 1 {
            if mayDiscard("继续恢复？") { preview(restore: text) }
            return
          }
          if choice != 0 { return }
        } else if backup {
          _ = alert("导入可编辑字段", "如需完整恢复，请使用相同手柄、固件和连接方式，先读取配置槽 \(r.slot ?? 1)。")
        }
        guard mayDiscard("载入新配置？") else { return }
        profile = p
        importedName = url.lastPathComponent
        exported = p
        tab = .buttons
        notify("已载入「\(p.name)」，尚未写入手柄。")
        warn(r)
      }
    } catch { report("打开失败", error.localizedDescription) }
  }
  func exportSnapshot() {
    guard let bytes = baseline, online else { return }
    let panel = NSSavePanel()
    panel.allowedContentTypes = [UTType(filenameExtension: "bin") ?? .data]
    panel.nameFieldStringValue = "Vader4Pro-Slot-\(slot).bin"
    guard panel.runModal() == .OK, let url = panel.url else { return }
    do {
      try Data(bytes.map { UInt8(clamping: $0) }).write(to: url, options: .atomic)
      notify("已导出上次读取的原始快照，未包含本地编辑。")
    } catch { report("导出失败", error.localizedDescription) }
  }
  func exportFile(_ format: String) {
    let panel = NSSavePanel()
    panel.allowedContentTypes = [UTType(filenameExtension: format) ?? .plainText]
    panel.nameFieldStringValue =
      profile.name.replacingOccurrences(of: "/", with: "-") + "." + format
    guard panel.runModal() == .OK, let url = panel.url else { return }
    run("导出配置", Request(op: "export", profile: profile, format: format)) { [self] r in
      do {
        guard let text = r.text else { throw Failure("未生成配置文件。") }
        try Data(text.utf8).write(to: url, options: .atomic)
        exported = profile
        notify("已导出 \(url.lastPathComponent)。")
        warn(r)
      } catch { report("导出失败", error.localizedDescription) }
    }
  }
  func reset(_ toFactory: Bool) {
    if mayDiscard("放弃当前编辑？") {
      profile = toFactory ? factory : original
      exported = nil
      importedName = nil
      notify(toFactory ? "已载入默认模板，未写入手柄。" : "已撤销配置槽的本地改动。")
    }
  }
}
