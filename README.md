# claude-desktop-linux

Unofficial native desktop app for [Claude](https://claude.ai), written in Rust
with `tao` + `wry` (WebKitGTK on Linux). Persistent login, external links open in
your browser, downloads go to `~/Downloads`.

## Dev
    nix develop        # or: direnv allow
    cargo run

## Build / run via Nix
    nix build
    nix run

## Shortcuts
Ctrl+R / F5 reload · Alt+←/→ back/forward · Alt+Home home · Ctrl +/-/0 zoom · F11 fullscreen · Ctrl+Q quit
