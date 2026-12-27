// Yonder on the Mac (docs/adr/0064): the web page (`yonder serve`) in a
// window of its own, with how much waits for the owner on the Dock and
// what is new as notifications. What is new, and what is said of it, is
// the page's to say (`shell`, `reveal` in web/index.html).
import AppKit
import UserNotifications
import WebKit

/// Where the daemon serves the page: `listen` under `[web]` in Yonder's
/// config; `YONDER_URL` before it.
func pageURL() -> URL? {
    let env = ProcessInfo.processInfo.environment
    if let said = env["YONDER_URL"] { return URL(string: said) }
    let home = env["YONDER_HOME"].map { URL(fileURLWithPath: $0) } ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".yonder")
    guard let config = try? String(contentsOf: home.appendingPathComponent("config.toml"), encoding: .utf8) else { return nil }
    var section = ""
    for line in config.split(separator: "\n").map({ $0.trimmingCharacters(in: .whitespaces) }) {
        if line.hasPrefix("[") { section = line; continue }
        let parts = line.split(separator: "\"", omittingEmptySubsequences: false)
        if section == "[web]", line.hasPrefix("listen"), parts.count >= 3, !parts[1].isEmpty { return URL(string: "http://\(parts[1])/") }
    }
    return nil
}

final class App: NSObject, NSApplicationDelegate, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler, UNUserNotificationCenterDelegate {
    var window: NSWindow!
    var web: WKWebView!
    let zh = Locale.preferredLanguages.first?.hasPrefix("zh") ?? false

    func applicationDidFinishLaunching(_: Notification) {
        let config = WKWebViewConfiguration()
        config.userContentController.add(self, name: "yonder")
        web = WKWebView(frame: .zero, configuration: config)
        web.navigationDelegate = self
        web.uiDelegate = self
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1280, height: 860), styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        window.title = "Yonder"
        window.isReleasedWhenClosed = false
        window.contentView = web
        window.center()
        window.setFrameAutosaveName("main")
        window.makeKeyAndOrderFront(nil)
        NSApp.mainMenu = menu()
        NSApp.activate(ignoringOtherApps: true)
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        center.requestAuthorization(options: [.alert, .sound]) { _, _ in }
        load()
        // The page's own timers rest while it is out of sight.
        Timer.scheduledTimer(withTimeInterval: 15, repeats: true) { [weak self] _ in self?.web.evaluateJavaScript("readMatters(); 0") }
    }

    /// The window closed, it goes on telling; pressed on the Dock, back.
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool { false }
    func applicationShouldHandleReopen(_: NSApplication, hasVisibleWindows _: Bool) -> Bool {
        window.makeKeyAndOrderFront(nil)
        return true
    }

    @objc func load() {
        guard let url = pageURL() else {
            web.loadHTMLString("<meta name='color-scheme' content='light dark'><p style='font:15px -apple-system;margin:40vh auto;text-align:center'>" + (zh ? "~/.yonder/config.toml 里还没有 [web] listen" : "No [web] listen in ~/.yonder/config.toml yet") + "</p>", baseURL: nil)
            return
        }
        web.load(URLRequest(url: url))
    }

    /// The page's (docs/adr/0072).
    @objc func settings() {
        window.makeKeyAndOrderFront(nil)
        web.evaluateJavaScript("openSettings(); 0")
    }

    /// The daemon isn't there yet, or starts again: asked again.
    func again() { DispatchQueue.main.asyncAfter(deadline: .now() + 5) { [weak self] in self?.load() } }
    func webView(_: WKWebView, didFailProvisionalNavigation _: WKNavigation!, withError _: Error) { again() }
    func webViewWebContentProcessDidTerminate(_: WKWebView) { load() }

    /// Links elsewhere open in the browser.
    func webView(_: WKWebView, createWebViewWith _: WKWebViewConfiguration, for action: WKNavigationAction, windowFeatures _: WKWindowFeatures) -> WKWebView? {
        if let url = action.request.url, ["http", "https"].contains(url.scheme) { NSWorkspace.shared.open(url) }
        return nil
    }

    func ask(_ words: String, cancel: Bool) -> Bool {
        let alert = NSAlert()
        alert.messageText = words
        alert.addButton(withTitle: zh ? "好" : "OK")
        if cancel { alert.addButton(withTitle: zh ? "取消" : "Cancel") }
        return alert.runModal() == .alertFirstButtonReturn
    }
    func webView(_: WKWebView, runJavaScriptAlertPanelWithMessage words: String, initiatedByFrame _: WKFrameInfo, completionHandler done: @escaping () -> Void) {
        _ = ask(words, cancel: false)
        done()
    }
    func webView(_: WKWebView, runJavaScriptConfirmPanelWithMessage words: String, initiatedByFrame _: WKFrameInfo, completionHandler done: @escaping (Bool) -> Void) {
        done(ask(words, cancel: true))
    }

    /// `{waits, news: [{id, title, body}]}`, as the page read something new.
    func userContentController(_: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let said = message.body as? [String: Any] else { return }
        let waits = said["waits"] as? Int ?? 0
        NSApp.dockTile.badgeLabel = waits > 0 ? String(waits) : nil
        // In front, the page shows it.
        if NSApp.isActive && window.isVisible { return }
        for one in said["news"] as? [[String: String]] ?? [] {
            let content = UNMutableNotificationContent()
            content.title = one["title"] ?? ""
            content.body = one["body"] ?? ""
            content.sound = .default
            UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: one["id"] ?? UUID().uuidString, content: content, trigger: nil))
        }
    }

    func userNotificationCenter(_: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler done: @escaping () -> Void) {
        window.makeKeyAndOrderFront(nil)
        web.callAsyncJavaScript("await reveal(id)", arguments: ["id": response.notification.request.identifier], in: nil, in: .page)
        done()
    }

    /// Copy, paste and the like go by the menu's keys.
    func menu() -> NSMenu {
        let bar = NSMenu()
        func add(_ title: String, _ items: [(String, Selector, String)]) {
            let sub = NSMenu(title: title)
            for (name, does, key) in items { sub.addItem(withTitle: name, action: does, keyEquivalent: key) }
            let top = NSMenuItem()
            top.submenu = sub
            bar.addItem(top)
        }
        add("Yonder", [(zh ? "设置…" : "Settings…", #selector(settings), ","), (zh ? "隐藏" : "Hide", #selector(NSApplication.hide(_:)), "h"), (zh ? "退出" : "Quit", #selector(NSApplication.terminate(_:)), "q")])
        add(zh ? "编辑" : "Edit", [(zh ? "撤销" : "Undo", Selector(("undo:")), "z"), (zh ? "重做" : "Redo", Selector(("redo:")), "Z"), (zh ? "剪切" : "Cut", #selector(NSText.cut(_:)), "x"), (zh ? "拷贝" : "Copy", #selector(NSText.copy(_:)), "c"), (zh ? "粘贴" : "Paste", #selector(NSText.paste(_:)), "v"), (zh ? "全选" : "Select All", #selector(NSText.selectAll(_:)), "a")])
        add(zh ? "窗口" : "Window", [(zh ? "重新载入" : "Reload", #selector(load), "r"), (zh ? "关闭" : "Close", #selector(NSWindow.performClose(_:)), "w"), (zh ? "最小化" : "Minimize", #selector(NSWindow.performMiniaturize(_:)), "m")])
        return bar
    }
}

let app = NSApplication.shared
let delegate = App()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
