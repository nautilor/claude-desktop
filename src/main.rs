//! Unofficial desktop client for Claude: a native window around https://claude.ai
//! with persistent sessions, external-link handling, downloads and shortcuts.

use std::path::PathBuf;

use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::{NewWindowResponse, WebContext, WebViewBuilder};

const HOME_URL: &str = "https://claude.ai/new";

/// Hosts that stay inside the app (app itself + common login providers).
const ALLOWED_HOSTS: &[&str] = &[
    "claude.ai",
    "anthropic.com",
    "claude.com",
    "accounts.google.com",
    "appleid.apple.com",
    "login.microsoftonline.com",
    "stripe.com",
    "hcaptcha.com",
    "challenges.cloudflare.com",
];

const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.4 Safari/605.1.15";

#[derive(Debug)]
enum UserEvent {
    Reload,
    Back,
    Forward,
    Home,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Fullscreen,
    Quit,
    ReloadCss,
}

/// Injected into every page: maps keyboard shortcuts to IPC messages.
const INIT_SCRIPT: &str = r#"
const ALLOWED = ["claude.ai","anthropic.com","claude.com","accounts.google.com","appleid.apple.com","login.microsoftonline.com","stripe.com","hcaptcha.com","challenges.cloudflare.com"];
document.addEventListener('click', (e) => {
  const a = e.target.closest && e.target.closest('a[href]');
  if (!a || e.defaultPrevented) return;
  let u; try { u = new URL(a.href, location.href); } catch (_) { return; }
  if (!/^(https?:|mailto:)$/.test(u.protocol)) return;
  const h = u.hostname;
  if (ALLOWED.some(d => h === d || h.endsWith('.' + d))) return;
  e.preventDefault();
  window.ipc.postMessage('open:' + u.href);
}, true);
window.addEventListener('keydown', (e) => {
  const ctrl = e.ctrlKey || e.metaKey;
  let cmd = null;
  if (ctrl && !e.shiftKey && e.key.toLowerCase() === 'r') cmd = 'reload';
  else if (e.key === 'F5') cmd = 'reload';
  else if (e.altKey && e.key === 'ArrowLeft') cmd = 'back';
  else if (e.altKey && e.key === 'ArrowRight') cmd = 'forward';
  else if (e.altKey && e.key === 'Home') cmd = 'home';
  else if (ctrl && (e.key === '+' || e.key === '=')) cmd = 'zoom_in';
  else if (ctrl && (e.key === '-' || e.key === '_')) cmd = 'zoom_out';
  else if (ctrl && e.key === '0') cmd = 'zoom_reset';
  else if (e.key === 'F11') cmd = 'fullscreen';
  else if (ctrl && e.key.toLowerCase() === 'q') cmd = 'quit';
  if (cmd) { e.preventDefault(); window.ipc.postMessage(cmd); }
}, true);
"#;

fn host_allowed(url: &str) -> bool {
    let Some(rest) = url.split("://").nth(1) else {
        // about:blank, data:, blob: etc.
        return true;
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    ALLOWED_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

fn open_external(url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") {
        if let Err(e) = open::that(url) {
            eprintln!("failed to open {url}: {e}");
        }
    }
}

fn data_dir() -> PathBuf {
    let dir = dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("claude-desktop");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

const DEFAULT_CSS: &str = "/* Custom CSS for Claude Desktop. Saved changes apply live.\n\
   Inspect the page to find variables/classes (right-click > Inspect), e.g.:\n\
\n\
   :root, .dark, [data-theme] {\n\
     --bg-000: #1e1e2e;\n\
   }\n\
*/\n";

fn css_path() -> PathBuf {
    let dir = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("claude-desktop");
    let _ = std::fs::create_dir_all(&dir);
    dir.join("custom.css")
}

fn read_css() -> String {
    let path = css_path();
    if !path.exists() {
        let _ = std::fs::write(&path, DEFAULT_CSS);
    }
    std::fs::read_to_string(&path).unwrap_or_default()
}

/// JS that (re)installs the user stylesheet.
fn css_script(css: &str) -> String {
    let escaped = css
        .replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${");
    format!(
        "(function(){{let css=`{escaped}`;\
         const apply=()=>{{let s=document.getElementById('__claude_desktop_css');\
         if(!s){{s=document.createElement('style');s.id='__claude_desktop_css';\
         (document.head||document.documentElement).appendChild(s);}}\
         s.textContent=css;}};\
         window.__applyUserCss=(c)=>{{css=c;apply();}};\
         if(document.documentElement)apply();\
         else document.addEventListener('DOMContentLoaded',apply);}})();"
    )
}

/// claude.ai embeds sandboxed frames on other origins (claudeusercontent.com,
/// preview.claude.ai) that get 403s when WebKit's tracking prevention
/// strips third-party cookies, so turn that off for this app.
#[cfg(target_os = "linux")]
fn relax_privacy(wv: &wry::WebView) {
    use webkit2gtk::{
        CookieAcceptPolicy, CookieManagerExt, SettingsExt, WebContextExt, WebViewExt,
        WebsiteDataManagerExt,
    };
    use wry::WebViewExtUnix;
    let view = wv.webview();
    if let Some(settings) = view.settings() {
        settings.set_enable_smooth_scrolling(true);
    }
    if let Some(ctx) = view.context() {
        if let Some(mgr) = ctx.website_data_manager() {
            mgr.set_itp_enabled(false);
            if let Some(cookies) = mgr.cookie_manager() {
                cookies.set_accept_policy(CookieAcceptPolicy::Always);
            }
        }
    }
}

/// A binary built in the dev shell and run outside it can't find the GLib TLS
/// backend (glib-networking) or GStreamer plugins. Bake in the build-time
/// paths and fall back to common distro locations.
#[cfg(target_os = "linux")]
fn setup_runtime_env() {
    // Prepend our directory to a colon-separated list. NixOS already sets
    // GIO_EXTRA_MODULES (gvfs, dconf), so "only if unset" would skip glib-networking.
    fn add_path(var: &str, baked: Option<&str>, fallbacks: &[&str]) {
        let found = baked
            .into_iter()
            .chain(fallbacks.iter().copied())
            .find(|p| std::path::Path::new(p).exists());
        let Some(dir) = found else { return };
        let merged = match std::env::var(var) {
            Ok(cur) if cur.split(':').any(|c| c == dir) => return,
            Ok(cur) if !cur.is_empty() => format!("{dir}:{cur}"),
            _ => dir.to_string(),
        };
        std::env::set_var(var, merged);
    }
    add_path(
        "GIO_EXTRA_MODULES",
        option_env!("GIO_MODULE_DIR"),
        &[
            "/usr/lib/x86_64-linux-gnu/gio/modules",
            "/usr/lib/aarch64-linux-gnu/gio/modules",
            "/usr/lib64/gio/modules",
            "/usr/lib/gio/modules",
        ],
    );
    add_path(
        "GST_PLUGIN_SYSTEM_PATH_1_0",
        option_env!("GST_PLUGIN_SYSTEM_PATH_1_0"),
        &[
            "/usr/lib/x86_64-linux-gnu/gstreamer-1.0",
            "/usr/lib64/gstreamer-1.0",
            "/usr/lib/gstreamer-1.0",
        ],
    );
}

fn main() -> wry::Result<()> {
    #[cfg(target_os = "linux")]
    setup_runtime_env();
    // WebKitGTK's DMABUF renderer misbehaves on some Wayland/GPU setups
    // (broken scrolling, blank frames). Respect an explicit user setting.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title("Claude")
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(1200.0, 800.0))
        .with_min_inner_size(LogicalSize::new(480.0, 400.0))
        .build(&event_loop)
        .expect("failed to create window");

    let mut context = WebContext::new(Some(data_dir()));

    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(HOME_URL)
        // Must match the real engine (WebKit): a Chrome UA fails bot checks.
        // A plain Safari UA also avoids Google's embedded-webview block.
        .with_user_agent(USER_AGENT)
        .with_initialization_script(INIT_SCRIPT)
        .with_initialization_script(css_script(&read_css()))
        .with_autoplay(true)
        .with_clipboard(true)
        .with_devtools(true)
        // Subframes (hCaptcha, Stripe, ...) also pass through this handler, so
        // never block here; off-site link clicks are intercepted in JS instead.
        .with_navigation_handler(|_url| true)
        // OAuth popups (Google sign-in) need a real popup that keeps its
        // `window.opener` link, so allowed hosts open as related in-app windows.
        .with_new_window_req_handler(|url: String, _features| {
            if host_allowed(&url) {
                NewWindowResponse::Allow
            } else {
                open_external(&url);
                NewWindowResponse::Deny
            }
        })
        .with_download_started_handler(|url, path| {
            let name = path
                .file_name()
                .map(|n| n.to_owned())
                .or_else(|| url.rsplit('/').next().map(Into::into))
                .unwrap_or_else(|| "download".into());
            let dir = dirs::download_dir().unwrap_or_else(|| PathBuf::from("."));
            *path = dir.join(name);
            true
        })
        .with_ipc_handler({
            let proxy = proxy.clone();
            move |req| {
                let body = req.body().as_str();
                if let Some(url) = body.strip_prefix("open:") {
                    open_external(url);
                    return;
                }
                let ev = match body {
                    "reload" => UserEvent::Reload,
                    "back" => UserEvent::Back,
                    "forward" => UserEvent::Forward,
                    "home" => UserEvent::Home,
                    "zoom_in" => UserEvent::ZoomIn,
                    "zoom_out" => UserEvent::ZoomOut,
                    "zoom_reset" => UserEvent::ZoomReset,
                    "fullscreen" => UserEvent::Fullscreen,
                    "quit" => UserEvent::Quit,
                    _ => return,
                };
                let _ = proxy.send_event(ev);
            }
        });

    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().expect("no default vbox");
        let wv = builder.build_gtk(vbox)?;
        relax_privacy(&wv);
        wv
    };
    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(&window)?;

    // Poll the CSS file and hot-reload on change.
    {
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            let mtime = || std::fs::metadata(css_path()).and_then(|m| m.modified()).ok();
            let mut last = mtime();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(500));
                let now = mtime();
                if now != last {
                    last = now;
                    if proxy.send_event(UserEvent::ReloadCss).is_err() {
                        break;
                    }
                }
            }
        });
    }

    let mut zoom = 1.0_f64;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        // Keep GTK alive on Linux; tao pumps it for us.
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            Event::UserEvent(ev) => match ev {
                UserEvent::Reload => {
                    let _ = webview.evaluate_script("location.reload()");
                }
                UserEvent::Back => {
                    let _ = webview.evaluate_script("history.back()");
                }
                UserEvent::Forward => {
                    let _ = webview.evaluate_script("history.forward()");
                }
                UserEvent::Home => {
                    let _ = webview.load_url(HOME_URL);
                }
                UserEvent::ZoomIn => {
                    zoom = (zoom + 0.1).min(3.0);
                    let _ = webview.zoom(zoom);
                }
                UserEvent::ZoomOut => {
                    zoom = (zoom - 0.1).max(0.5);
                    let _ = webview.zoom(zoom);
                }
                UserEvent::ZoomReset => {
                    zoom = 1.0;
                    let _ = webview.zoom(zoom);
                }
                UserEvent::Fullscreen => {
                    use tao::window::Fullscreen;
                    let next = if window.fullscreen().is_some() {
                        None
                    } else {
                        Some(Fullscreen::Borderless(None))
                    };
                    window.set_fullscreen(next);
                }
                UserEvent::ReloadCss => {
                    let css = read_css();
                    let escaped = css
                        .replace('\\', "\\\\")
                        .replace('`', "\\`")
                        .replace("${", "\\${");
                    let _ = webview.evaluate_script(&format!(
                        "window.__applyUserCss&&window.__applyUserCss(`{escaped}`)"
                    ));
                }
                UserEvent::Quit => *control_flow = ControlFlow::Exit,
            },
            _ => {}
        }
    });
}
