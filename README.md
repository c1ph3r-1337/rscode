<p align="center">
  <img src="assets/rscode-logo.png" alt="RSCode logo" width="132">
</p>

<h1 align="center">RSCode</h1>

<p align="center">
  A fast, native Rust code editor built with GPUI — tailored for Rust development with VS Code parity and zero Electron overhead.
</p>

<p align="center">
  <a href="#download"><b>Download</b></a>
  &nbsp;·&nbsp;
  <a href="#features">Features</a>
  &nbsp;·&nbsp;
  <a href="#native-extensions--themes">Extensions &amp; Themes</a>
  &nbsp;·&nbsp;
  <a href="#keyboard-shortcuts">Shortcuts</a>
  &nbsp;·&nbsp;
  <a href="#build--install"><b>Build</b></a>
  &nbsp;·&nbsp;
  <a href="#configuration">Config</a>
  &nbsp;·&nbsp;
  <a href="#project-structure">Architecture</a>
</p>

---

<p align="center">
  <img src="assets/rscode-demo.gif" alt="RSCode demo tour — start screen, Rust semantic highlighting, inlay hints, Quick Open, multi-tab bar, Finder, Terminal, Extensions, and live theme switching" width="900">
</p>

## Features

- **Native GPUI rendering** — GPU-accelerated UI, smooth scrolling, crisp proportional and monospace text shaping (`SF Pro Rounded` with automatic italic fallback resolution via `fc-match`), zero-drift caret and click placement.
- **`rust-analyzer` LSP built in** — UTF-8/UTF-16 position-encoding negotiation, graceful `shutdown`/`exit`, `stderr` ring-buffer logging (**LSP Log** tab), `$/cancelRequest` staleness guards, real `workspace/configuration`, semantic highlighting (`mutable`, `unsafe`, `deprecated` modifiers), inlay type/parameter hints with double-click insertion, cursor-anchored IntelliSense suggest widget, ghost text completions, rich Markdown hover docs, wavy diagnostic squiggles with codes/related info (**Problems** tab), `Ctrl+.` Code Actions popup, Go to Definition (`F12`), References (`Shift+F12`), and Document Formatting (`Shift+Alt+F`).
- **Native TOML + Taplo LSP** — Dedicated TOML 1.0 tokenizer (tables, dotted/quoted keys, escapes, numbers, dates, inline tables) plus multi-server `taplo lsp stdio` backend (auto-falls back to locally installed `tamasfe.even-better-toml`'s `dist/server.js` under `node --stdio` when `taplo` is not in `PATH`).
- **Workspace file watching** — `notify`-backed recursive watcher emitting `workspace/didChangeWatchedFiles` for `Cargo.toml`, `Cargo.lock`, `*.rs`, `*.toml`, and `taplo.toml`.
- **Full-line syntax fallback** — Unlinked scratch `.rs` files preserve accurate coloring for macros (`println!`), namespaces (`io::`), function calls, primitives (`i32`, `u32`), escapes (`\n`, `\x..`, `\u{..}`), and format placeholders (`{}` / `{var}`).
- **Smart editor ergonomics** — Toggleable multi-tab open buffers bar and persistent bottom Status Bar (`RA`/`Taplo`, clickable error/warn counts, `Ln/Col`, encoding, language), auto-closing brackets and quotes, closer skip-over, smart 3-line `Enter` inside pairs, rainbow bracket pairs and vertical bracket guides, Sticky Scroll, closing-brace labels (`} fn main`), `▶ Run` CodeLens, undo/redo (`Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y`), full mouse/keyboard selection, surround selection, and right-click editor context menu.
- **Persistent cross-file Finder** — Case-sensitive toggle, inline highlight of active and secondary matches, `F3` / `Shift+F3` cycling, and focus-isolated input.
- **Quick Open & Command Palette** — `Ctrl+P` with Material icons, relative paths, recently opened files first, `:line` / `file:line` jump, `>` switch to Command Palette, blinking caret, keybinding chips, and per-row `×` close/remove buttons.
- **Explorer & inline editing** — Right-click context menu (New File/Folder, Cut/Copy/Paste, Rename `F2`, Delete to Trash, Reveal in File Manager, Open in Terminal), inline blinking caret placed directly next to the focused file, click-outside cancel, and Git status badges with a single scroll-tracking overview indicator.
- **Integrated Terminal & interactive Output** — Embedded shell with cursor editing, history, and independent scroll; interactive `stdin` support for running Rust programs (`cargo run`, `--bin`, `--example`, or standalone `rustc` for files with `fn main`).
- **Live `Cargo.toml` crate checker** — Bounded (`≤4` concurrent `curl`) parser for `[dependencies]`, `[dev-dependencies]`, `[build-dependencies]`, and `[workspace.dependencies]` with strict crate-name validation and a 24-hour TTL disk cache (`~/.cache/rscode-custom/crates_cache.json`), displaying inline `✓ latest` or clickable `↑ latest` upgrade badges.

## Native Extensions & Themes

RSCode shows **only** extensions and themes that work natively inside the editor (no Node/Electron extension host):

| Item | Type | Native Capability |
| --- | --- | --- |
| `builtin.rust-syntax` | Built-in Extension | Toggleable enhanced native Rust grammar rules (lifetimes, escaped chars, byte/raw strings, `Self`, `ALL_CAPS` constants, `dyn`/`do`/`try`/`yield`) |
| `rust-lang.rust-analyzer` | Extension | Live LSP (semantic tokens, inlay hints, hover, completions, diagnostics, Go to Definition) |
| `tamasfe.even-better-toml` | Extension | Native TOML 1.0 syntax tokenizer + Taplo LSP (`taplo lsp stdio` or Node `dist/server.js --stdio` fallback when available) |
| `fill-labs.dependi` | Extension | Built-in `src/crates.rs` live `Cargo.toml` `crates.io` version checking & one-click upgrades |
| `pkief.material-icon-theme` | Extension | File and folder SVG icons in Explorer, titlebar, and Quick Open |
| 9 Built-in Themes | Theme | `Default` (dark charcoal + orange), `Material Ocean Green`, `Material Theme Ocean`, `Tokyo Night`, `Catppuccin Mocha`, `Nord`, `Rose Pine`, `Gruvbox Dark`, `One Dark Pro` |

Clicking any item in the Extensions sidebar opens a VS Code-style detail view in the main pane with **Enable/Disable**, **Check Update / Update**, **Uninstall**, **README**, and installation metadata. Pre-release Open VSX builds are ignored to prevent phantom update badges.

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+P` | Command Palette |
| `Ctrl+P` | Quick Open (`:line` to jump, `>` for commands) |
| `Ctrl+Shift+X` | Extensions & Themes sidebar |
| `Ctrl+Shift+E` | Explorer sidebar |
| `Ctrl+B` | Toggle sidebar |
| `Ctrl+F` | Find in file (`F3` / `Shift+F3` next/prev) |
| `Ctrl+\`` | Toggle integrated terminal |
| `F5` | Run active Rust file / Cargo target |
| `Ctrl+S` | Save (Auto Save enabled by default) |
| `Ctrl+Shift+=` / `Ctrl+Shift+-` / `Ctrl+0` | Zoom in / out / reset |
| `Ctrl+,` | Settings toggles |
| `F2` | Rename selected Explorer item |
| `Ctrl+.` | Code Actions popup (quick fixes) |
| `F12` / `Shift+F12` | Go to Definition / Find References |
| `Shift+Alt+F` | Format document (`rustfmt` / Taplo) |
| `Ctrl+Z` / `Ctrl+Shift+Z` (`Ctrl+Y`) | Undo / Redo |
| `Ctrl+/` | Toggle line comment |
| `Ctrl+D` | Duplicate line |

## Download

Prebuilt Linux x86_64 binaries are published on [GitHub Releases](https://github.com/c1ph3r-1337/rscode/releases/latest):

```sh
curl -fsSL https://github.com/c1ph3r-1337/rscode/releases/latest/download/rscode-linux-x86_64.tar.gz -o /tmp/rscode.tar.gz
tar -xzf /tmp/rscode.tar.gz -C /tmp
/tmp/rscode-linux-x86_64/install.sh
```

Or download the standalone `rscode-linux-x86_64` binary directly from the release page and verify it against `SHA256SUMS.txt`.

## Build & Install

Requires Rust (`stable`), `curl`, and a working `rust-analyzer` binary in `PATH`.

```sh
cargo test
cargo build --release
cp target/release/rscode ~/.local/bin/.rscode.new
chmod 0755 ~/.local/bin/.rscode.new
mv -f ~/.local/bin/.rscode.new ~/.local/bin/rscode
```

## Configuration

User preferences live separately from the binary at `~/.config/rscode-custom/config.json`:

- Theme, font family & size, zoom level, sidebar side/width/visibility
- Auto Save (`auto_save`, `auto_save_delay_ms`), inlay hints, sticky scroll, closing-brace labels, CodeLens
- `recent_folders`, `recent_files`, `recent_commands`, `disabled_extensions`
- `color_overrides` imported from VS Code's `workbench.colorCustomizations` when empty

## Project Structure

| File | Responsibility |
| --- | --- |
| [`src/main.rs`](src/main.rs) | App entry point, GPUI window setup, embedded SVG assets |
| [`src/workbench.rs`](src/workbench.rs) | Layout, editor rendering, hover card, Quick Open/Command Palette, Explorer, Extensions view, bottom panels (`Output`/`Problems`/`References`/`LSP Log`/`Terminal`), Status Bar, tab bar, toast |
| [`src/editor/`](src/editor/) | `buffer.rs` (buffer state, editing, selection, smart brackets/quotes, undo/redo, revision caches, cross-file Finder) & `tabs.rs` (`BufferManager`) |
| [`src/lsp/`](src/lsp/) | Modular multi-server LSP (`client.rs`, `encoding.rs`, `transport.rs`, `types.rs`, `rust_analyzer.rs`, `taplo.rs`, `manager.rs`) |
| [`src/syntax/`](src/syntax/) | `rust.rs` (full-line tokenizer, string fragment escapes/placeholders, local `let` hint fallback, scopes) & `toml.rs` (TOML 1.0 tokenizer) |
| [`src/watcher.rs`](src/watcher.rs) | `notify`-backed recursive workspace watcher for `didChangeWatchedFiles` |
| [`src/security.rs`](src/security.rs) | Strict crate/extension/URL/delete-path validation guards |
| [`src/crates.rs`](src/crates.rs) | `Cargo.toml` dependency parser, semver comparator, bounded async `crates.io` lookup with 24h TTL cache |
| [`src/git.rs`](src/git.rs) | Git status scanner and `-U0` diff hunk parser |
| [`src/theme.rs`](src/theme.rs) | Built-in color themes and VS Code hex color overrides |
| [`src/config.rs`](src/config.rs) | Persistent config, recents, disabled extensions, terminal resolution |

## License

Personal custom build — see upstream [rokartur/rscode](https://github.com/rokartur/rscode) for inspiration.
