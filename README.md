<div align="center">

<img src="assets/banner.png" alt="RSCode — A fast, native Rust code editor built with GPUI" width="880" />

<br /><br />

Zero Electron overhead · First-class `rust-analyzer` & TOML/Taplo LSP · Clean, minimal UI.  
<sub><b>Built primarily for Rust development</b> (`.rs` &amp; `Cargo.toml` / TOML) — not a general-purpose multi-language IDE.</sub>

<p>
  <a href="https://github.com/c1ph3r-1337/rscode/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/c1ph3r-1337/rscode?style=flat-square&color=f48430&labelColor=141210" /></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024%20Edition-f48430?style=flat-square&labelColor=141210" />
  <img alt="GPUI" src="https://img.shields.io/badge/UI-GPUI-f48430?style=flat-square&labelColor=141210" />
  <img alt="Platform" src="https://img.shields.io/badge/Platform-Linux%20x86__64-f48430?style=flat-square&labelColor=141210" />
  <img alt="License" src="https://img.shields.io/badge/License-MIT-f48430?style=flat-square&labelColor=141210" />
</p>

<p>
  <a href="#install"><b>Install</b></a> ·
  <a href="#features">Features</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#extensions--themes">Extensions &amp; Themes</a> ·
  <a href="#shortcuts">Shortcuts</a> ·
  <a href="#configuration">Config</a> ·
  <a href="#architecture">Architecture</a>
</p>

<br />

<img src="assets/rscode-demo.gif" alt="RSCode live demo — start screen, Rust semantic highlighting, live typing, inlay hints, Quick Open, multi-tab & status bar toggles, Finder, Terminal, Extensions, and live theme switching" width="860" />

</div>

<br />

## Features

<p align="center">
  <img src="assets/features.svg" alt="RSCode features overview" width="900" />
</p>

---

## Benchmarks

<p align="center">
  <img src="assets/benchmarks.svg" alt="RSCode 0.2.0 benchmark comparing Light and Heavy Rust projects against Zed 1.10.0, rokartur/rscode, and VS Code 1.123.0" width="880" />
</p>

---

## Extensions & Themes

<p align="center">
  <img src="assets/extensions.svg" alt="RSCode native extensions and 9 built-in themes" width="900" />
</p>

> Clicking any item opens a VS Code-style detail pane with **Enable/Disable**, **Check Update / Update** (pre-release Open VSX builds filtered out), **Uninstall**, **README**, and installation metadata.

---

## Shortcuts

<p align="center">
  <img src="assets/shortcuts.svg" alt="RSCode keyboard shortcuts" width="900" />
</p>

<details>
<summary><b>View toggles in Command Palette</b></summary>

- `View: Toggle Status Bar` — show/hide the bottom status bar (persisted in `config.json`)
- `View: Toggle Multiple Tabs` — switch between multi-tab bar and single-tab mode (persisted in `config.json`)
- `View: Toggle Sticky Scroll` · `Editor: Toggle Inlay Hints` · `File: Toggle Auto Save`
- `rust-analyzer: Reload Workspace` · `rust-analyzer: Run Cargo Check (Flycheck)`

</details>

---

## Install

### Prebuilt Binary (Linux x86_64)

Download from [GitHub Releases](https://github.com/c1ph3r-1337/rscode/releases/latest):

```sh
curl -fsSL https://github.com/c1ph3r-1337/rscode/releases/latest/download/rscode-linux-x86_64.tar.gz -o /tmp/rscode.tar.gz
tar -xzf /tmp/rscode.tar.gz -C /tmp
/tmp/rscode-linux-x86_64/install.sh
```

Verify standalone downloads against `SHA256SUMS.txt` on the release page.

### Build from Source

Requires Rust (`stable`), `curl`, and `rust-analyzer` in `PATH` *(optional: `taplo` or `node` for TOML LSP)*.

```sh
cargo test --all-targets
cargo build --release
cp target/release/rscode ~/.local/bin/.rscode.new
chmod 0755 ~/.local/bin/.rscode.new
mv -f ~/.local/bin/.rscode.new ~/.local/bin/rscode
```

---

## Configuration

Stored at `~/.config/rscode-custom/config.json`:

- **Appearance:** `theme`, `font_family`, `font_size`, `zoom_level`, `color_overrides` (auto-imported from VS Code when empty)
- **Layout & View:** `sidebar_visible`, `sidebar_right`, `sidebar_width`, `status_bar_visible`, `multi_tab`, `sticky_scroll`, `closing_brace_hints`, `inlay_hints`, `code_lens`
- **Editing & State:** `auto_save`, `auto_save_delay_ms`, `terminal`, `recent_folders`, `recent_files`, `recent_commands`, `disabled_extensions`

---

## Architecture

<p align="center">
  <img src="assets/architecture.svg" alt="RSCode source architecture and module line counts" width="900" />
</p>

---

<div align="center">
  <sub>MIT License</sub>
</div>
