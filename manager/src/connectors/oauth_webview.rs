//! Native macOS `WKWebView` OAuth helper for capturing custom-scheme callbacks (`hms://`).

#[cfg(target_os = "macos")]
use std::io::Write;
use std::process::Command;
#[cfg(target_os = "macos")]
use std::process::Stdio;

pub(super) enum WebviewOutcome {
    #[cfg(target_os = "macos")]
    Callback(String),
    #[cfg(target_os = "macos")]
    Cancelled,
    Unavailable(String),
}

#[cfg(target_os = "macos")]
pub(super) fn open_native_webview(auth_url: &str, completion_prefix: &str) -> WebviewOutcome {
    let mut child = match Command::new("/usr/bin/swift")
        .args(["-", auth_url, completion_prefix])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return WebviewOutcome::Unavailable(format!("swift unavailable: {error}")),
    };
    if let Some(mut stdin) = child.stdin.take() {
        if let Err(error) = stdin.write_all(MACOS_WEBVIEW_SWIFT.as_bytes()) {
            return WebviewOutcome::Unavailable(format!("swift stdin: {error}"));
        }
    }
    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(error) => return WebviewOutcome::Unavailable(format!("swift wait: {error}")),
    };
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if output.status.success() && stdout.starts_with(completion_prefix) {
        return WebviewOutcome::Callback(stdout);
    }
    if output.status.code() == Some(2) {
        return WebviewOutcome::Cancelled;
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    WebviewOutcome::Unavailable(if stderr.is_empty() {
        "Окно входа закрылось без callback URL".to_owned()
    } else {
        stderr
    })
}

#[cfg(not(target_os = "macos"))]
pub(super) fn open_native_webview(_auth_url: &str, _completion_prefix: &str) -> WebviewOutcome {
    WebviewOutcome::Unavailable(
        "Войдите в браузере и вставьте итоговый адрес hms://redirect_url?...".to_owned(),
    )
}

pub(super) fn open_system_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(url).spawn();
}

#[cfg(target_os = "macos")]
const MACOS_WEBVIEW_SWIFT: &str = r#"
import AppKit
import WebKit

let args = CommandLine.arguments
guard args.count >= 3, let startURL = URL(string: args[1]) else {
    fputs("missing auth url\n", stderr)
    exit(1)
}
let completionPrefix = args[2]

final class LoginDelegate:
    NSObject,
    NSApplicationDelegate,
    NSWindowDelegate,
    WKNavigationDelegate,
    WKUIDelegate,
    WKURLSchemeHandler
{
    let startURL: URL
    let completionPrefix: String
    var window: NSWindow!
    var webView: WKWebView!
    var finished = false

    init(startURL: URL, completionPrefix: String) {
        self.startURL = startURL
        self.completionPrefix = completionPrefix
        super.init()
    }

    private func completeIfMatches(_ raw: String?) -> Bool {
        guard !finished, let raw = raw, raw.hasPrefix(completionPrefix) else {
            return false
        }
        finished = true
        print(raw)
        fflush(stdout)
        window.close()
        NSApp.terminate(nil)
        return true
    }

    private func setupMainMenu() {
        let mainMenu = NSMenu()
        let appMenuItem = NSMenuItem()
        let appMenu = NSMenu()
        appMenu.addItem(
            withTitle: "Close Window",
            action: #selector(NSWindow.performClose(_:)),
            keyEquivalent: "w"
        )
        appMenu.addItem(
            withTitle: "Quit",
            action: #selector(NSApplication.terminate(_:)),
            keyEquivalent: "q"
        )
        appMenuItem.submenu = appMenu
        mainMenu.addItem(appMenuItem)

        let editMenuItem = NSMenuItem()
        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        let redo = editMenu.addItem(
            withTitle: "Redo",
            action: Selector(("redo:")),
            keyEquivalent: "z"
        )
        redo.keyEquivalentModifierMask = [.command, .shift]
        editMenu.addItem(NSMenuItem.separator())
        editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(
            withTitle: "Paste",
            action: #selector(NSText.paste(_:)),
            keyEquivalent: "v"
        )
        editMenu.addItem(
            withTitle: "Select All",
            action: #selector(NSText.selectAll(_:)),
            keyEquivalent: "a"
        )
        editMenuItem.submenu = editMenu
        mainMenu.addItem(editMenuItem)
        NSApp.mainMenu = mainMenu
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        setupMainMenu()
        let rect = NSRect(x: 0, y: 0, width: 480, height: 680)
        window = NSWindow(
            contentRect: rect,
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.title = "Вход в Huawei Health"
        window.center()
        window.delegate = self

        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        if let scheme = URL(string: completionPrefix)?.scheme, !scheme.isEmpty {
            config.setURLSchemeHandler(self, forURLScheme: scheme)
        }
        webView = WKWebView(frame: rect, configuration: config)
        webView.navigationDelegate = self
        webView.uiDelegate = self
        window.contentView = webView
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(webView)
        NSApp.activate(ignoringOtherApps: true)
        webView.load(URLRequest(url: startURL))
    }

    func webView(_ webView: WKWebView, start urlSchemeTask: WKURLSchemeTask) {
        let url = urlSchemeTask.request.url?.absoluteString
        if !completeIfMatches(url) {
            urlSchemeTask.didFailWithError(
                NSError(domain: NSURLErrorDomain, code: NSURLErrorCancelled)
            )
        }
    }

    func webView(_ webView: WKWebView, stop urlSchemeTask: WKURLSchemeTask) {}

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationAction: WKNavigationAction,
        decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
    ) {
        if completeIfMatches(navigationAction.request.url?.absoluteString) {
            decisionHandler(.cancel)
            return
        }
        decisionHandler(.allow)
    }

    func webView(
        _ webView: WKWebView,
        didFailProvisionalNavigation navigation: WKNavigation!,
        withError error: Error
    ) {
        let nsError = error as NSError
        let failing = (nsError.userInfo[NSURLErrorFailingURLErrorKey] as? URL)?.absoluteString
        _ = completeIfMatches(failing)
    }

    func webView(
        _ webView: WKWebView,
        createWebViewWith configuration: WKWebViewConfiguration,
        for navigationAction: WKNavigationAction,
        windowFeatures: WKWindowFeatures
    ) -> WKWebView? {
        if let url = navigationAction.request.url {
            if !completeIfMatches(url.absoluteString) {
                webView.load(URLRequest(url: url))
            }
        }
        return nil
    }

    func windowWillClose(_ notification: Notification) {
        if !finished {
            exit(2)
        }
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let delegate = LoginDelegate(startURL: startURL, completionPrefix: completionPrefix)
app.delegate = delegate
app.run()
"#;

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::MACOS_WEBVIEW_SWIFT;

    #[test]
    fn webview_script_installs_edit_menu_and_focuses_webview() {
        for needle in [
            "NSApp.mainMenu = mainMenu",
            "#selector(NSText.paste(_:))",
            "#selector(NSText.copy(_:))",
            "#selector(NSText.cut(_:))",
            "#selector(NSText.selectAll(_:))",
            "window.makeFirstResponder(webView)",
        ] {
            assert!(
                MACOS_WEBVIEW_SWIFT.contains(needle),
                "MACOS_WEBVIEW_SWIFT missing {needle}"
            );
        }
    }
}
