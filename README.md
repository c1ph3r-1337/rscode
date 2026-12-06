# vscode-rs

A minimal, borderless, 120fps native Linux code editor written in pure Rust using Zed's **GPUI** (`wgpu` + Wayland/X11) stack, recreating VS Code's core workbench with low RAM overhead and zero Electron/Node.js runtime.

## Highlights

- **120fps GPU UI (`gpui`):** Borderless Wayland/Hyprland window (`WindowBackgroundAppearance::Blurred`) with smooth interpolated caret animation and viewport-only line shaping.
- **Minimalist Workbench:**
  - Centered single-tab header with Material Icon Theme file icon, opaque matching background, and hover-only action buttons (`Run`, `Auto-Fix`, `Terminal`, `Close`).
  - Right-docked Explorer with `New File`, `New Folder`, `Refresh`, and `Collapse All` header icons, hidden tree twisties, and pure-Rust `gix` Git status colors.
  - Centered floating Command Palette (`Ctrl+Shift+P`) and Quick Open (`Ctrl+P`) over a dimmed blurred backdrop — including **Open File** (`Ctrl+O`), **Open Folder** (`Ctrl+Shift+O`), and inline path browsing (`/`, `~/`).
  - Lazy-spawned integrated terminal (`portable-pty` + `alacritty_terminal`) and one-click `Run` (`F5`).
  - Pure-Rust async JSON-RPC LSP client (`rust-analyzer`, `pyright`, `clangd`, `bash-language-server`) with `Ctrl+.` Auto-Fix.
  - Built-in **Ocean Teal** and **Aura Spirit Dracula** themes.

## Keybindings

| Shortcut | Action |
|---|---|
| `Ctrl+P` | Quick Open (or type `/` or `~/` to browse paths) |
| `Ctrl+Shift+P` | Command Palette |
| `Ctrl+O` / `Ctrl+Shift+O` | Open File / Open Folder dialog |
| `Ctrl+Shift+E` / `Ctrl+B` | Focus / Toggle Right Explorer Sidebar |
| `Ctrl+Shift+X` | Extensions, Themes & Language Servers |
| `Ctrl+`` ` / `Ctrl+J` | Toggle Integrated Terminal |
| `F5` | Save & Run Active File in Terminal |
| `Ctrl+.` | LSP Auto-Fix / Code Action |
| `Ctrl+F` | Find in File |
| `Ctrl+D` | Select Next Occurrence (Multi-Cursor) |
| `Ctrl+=` / `Ctrl+-` | Increase / Decrease Editor Font Size |

## Build from Source

```bash
git clone https://github.com/c1ph3r-1337/vscode-rs.git
cd vscode-rs
cargo build --release -p vsc_app
./target/release/vscode-rs /path/to/project
```

Configuration is stored at `~/.config/vscode-rust/settings.json`.
