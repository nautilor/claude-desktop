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

## Themes
Ready-made colour schemes live in `themes/` (one-dark, tokyo-night, catppuccin-mocha,
catppuccin-latte, gruvbox-dark, nord, dracula, rose-pine). Apply one:

    mkdir -p ~/.config/claude-desktop
    cp themes/tokyo-night.css ~/.config/claude-desktop/custom.css

Changes apply live. Edit `custom.css` freely; use right-click > Inspect to find more variables.
