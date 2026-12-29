import AppKit
import SwiftUI

@main
@MainActor
struct Penguin {
  static func main() {
    let app = NSApplication.shared
    let delegate = Controller()
    app.setActivationPolicy(.regular)
    app.appearance = NSAppearance(named: .darkAqua)
    app.delegate = delegate
    withExtendedLifetime(delegate) { app.run() }
  }
}

@MainActor
final class Controller: NSObject, NSApplicationDelegate, NSWindowDelegate, NSMenuItemValidation {
  var window: NSWindow?
  var session: Session?
  let monitor = GameMonitor()
  private var closing = false
  private var pendingURL: URL?
  func application(_ sender: NSApplication, open urls: [URL]) {
    guard let u = urls.first else { return }
    if let s = session {
      if s.busy == nil { s.open(u) } else { NSSound.beep() }
    } else {
      pendingURL = u
    }
  }
  func applicationDidFinishLaunching(_ notification: Notification) {
    signal(SIGPIPE, SIG_IGN)
    do {
      guard let profile = try Bridge.send(Request(op: "default")).profile else {
        throw Failure("内置配置模板损坏。")
      }
      let state = Session(profile: profile)
      self.session = state
      let w = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 1130, height: 762),
        styleMask: [.titled, .resizable, .fullSizeContentView, .miniaturizable, .closable],
        backing: .buffered, defer: false)
      window = w
      w.delegate = self
      w.title = "Space Penguin"
      w.titleVisibility = .hidden
      w.titlebarAppearsTransparent = true
      w.isReleasedWhenClosed = false
      w.isMovableByWindowBackground = true
      w.contentMinSize = NSSize(width: 1010, height: 675)
      w.backgroundColor = NSColor(Color.base)
      let host = NSHostingView(rootView: Workspace(session: state, monitor: monitor))
      host.sizingOptions = []
      w.contentView = host
      w.setContentSize(NSSize(width: 1130, height: 762))
      w.center()
      configureMenu()
      #if SCREENSHOTS
        w.orderBack(nil)
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { self.capture(0) }
      #else
        w.setFrameAutosaveName("SpacePenguinWindow")
        w.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        if let pending = pendingURL {
          pendingURL = nil
          state.open(pending)
        }
      #endif
    } catch {
      let a = NSAlert()
      a.messageText = "无法启动 Space Penguin"
      a.informativeText = error.localizedDescription
      a.runModal()
      NSApp.terminate(nil)
    }
  }
  func windowShouldClose(_ sender: NSWindow) -> Bool {
    closing = session?.mayClose() ?? true
    return closing
  }
  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
  func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
    closing || session?.mayClose() != false ? .terminateNow : .terminateCancel
  }
  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool
  {
    if !flag { window?.makeKeyAndOrderFront(nil) }
    return true
  }
  func configureMenu() {
    let bar = NSMenu()
    NSApp.mainMenu = bar
    func menu(_ name: String) -> NSMenu {
      let item = NSMenuItem()
      bar.addItem(item)
      let m = NSMenu(title: name)
      item.submenu = m
      return m
    }
    func add(
      _ m: NSMenu, _ title: String, _ action: Selector, _ key: String = "", _ custom: Bool = false
    ) {
      let item = m.addItem(withTitle: title, action: action, keyEquivalent: key)
      if custom { item.target = self }
    }
    let app = menu("Space Penguin")
    add(app, "关于 Space Penguin", #selector(about), "", true)
    add(app, "开源许可", #selector(licenses), "", true)
    app.addItem(.separator())
    add(app, "隐藏 Space Penguin", #selector(NSApplication.hide(_:)), "h")
    add(app, "退出 Space Penguin", #selector(NSApplication.terminate(_:)), "q")
    let file = menu("文件")
    add(file, "导入配置…", #selector(load), "o", true)
    add(file, "导出为 JSON…", #selector(exportJSON), "s", true)
    add(file, "导出为 TOML…", #selector(exportTOML), "S", true)
    file.addItem(.separator())
    add(file, "载入备份…", #selector(restore), "", true)
    add(file, "显示备份目录", #selector(folder), "", true)
    file.addItem(.separator())
    add(file, "关闭窗口", #selector(NSWindow.performClose(_:)), "w")
    let edit = menu("编辑")
    for (title, act, key) in [
      ("撤销", "undo:", "z"), ("重做", "redo:", "Z"), ("剪切", "cut:", "x"), ("拷贝", "copy:", "c"),
      ("粘贴", "paste:", "v"), ("全选", "selectAll:", "a"),
    ] {
      add(edit, title, NSSelectorFromString(act), key)
    }
    let view = menu("显示")
    for (i, tab) in Tab.allCases.enumerated() {
      add(view, tab.rawValue, #selector(jump(_:)), String(i + 1), true)
      view.items.last?.tag = i
    }
    let win = menu("窗口")
    add(win, "最小化", #selector(NSWindow.performMiniaturize(_:)), "m")
    add(win, "缩放", #selector(NSWindow.performZoom(_:)))
    NSApp.windowsMenu = win
  }
  func validateMenuItem(_ item: NSMenuItem) -> Bool {
    session?.busy == nil && NSApp.modalWindow == nil
  }
  @objc func jump(_ sender: NSMenuItem) { session?.tab = Tab.allCases[sender.tag] }
  @objc func load() { session?.loadFile() }
  @objc func exportJSON() { session?.exportFile("json") }
  @objc func exportTOML() { session?.exportFile("toml") }
  @objc func restore() { session?.loadFile(backup: true) }
  @objc func folder() { session?.folder() }
  @objc func about() { NSApp.orderFrontStandardAboutPanel(nil) }
  @objc func licenses() {
    if let u = Bundle.main.resourceURL?.appendingPathComponent("Licenses/README.txt") {
      NSWorkspace.shared.open(u)
    }
  }
  #if SCREENSHOTS
    private func capture(_ index: Int) {
      guard let host = window?.contentView, let state = session, index < Tab.allCases.count else {
        NSApp.terminate(nil)
        return
      }
      state.tab = Tab.allCases[index]
      DispatchQueue.main.asyncAfter(deadline: .now() + 0.38) {
        host.layoutSubtreeIfNeeded()
        let rect = host.bounds
        if let bitmap = host.bitmapImageRepForCachingDisplay(in: rect) {
          host.cacheDisplay(in: rect, to: bitmap)
          let out = URL(fileURLWithPath: CommandLine.arguments[1]).appendingPathComponent(
            "page-\(index).png")
          try? bitmap.representation(using: .png, properties: [:])?.write(to: out)
        }
        self.capture(index + 1)
      }
    }
  #endif
}
