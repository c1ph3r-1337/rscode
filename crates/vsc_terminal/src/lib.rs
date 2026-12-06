use alacritty_terminal::event::{Event as AlacEvent, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config as TermConfig, Term};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor, Processor};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::thread;

type WakeCallback = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

#[derive(Clone)]
pub struct TermListener {
    wake_cb: WakeCallback,
}

impl EventListener for TermListener {
    fn send_event(&self, _event: AlacEvent) {
        if let Some(cb) = self.wake_cb.lock().as_ref() {
            cb();
        }
    }
}

struct SimpleDims {
    cols: usize,
    rows: usize,
}

impl Dimensions for SimpleDims {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone, Debug)]
pub struct TerminalCellSnapshot {
    pub c: char,
    pub fg: u32,
    pub bg: u32,
}

#[derive(Clone, Debug)]
pub struct TerminalSnapshot {
    pub cols: usize,
    pub rows: usize,
    pub cursor_col: usize,
    pub cursor_row: usize,
    pub lines: Vec<String>,
    pub cell_colors: Vec<Vec<(u32, u32)>>,
}

pub struct TerminalSession {
    term: Arc<FairMutex<Term<TermListener>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    wake_cb: WakeCallback,
    cols: Arc<Mutex<u16>>,
    rows: Arc<Mutex<u16>>,
}

impl TerminalSession {
    pub fn spawn(cwd: &Path, shell_override: Option<&str>, cols: u16, rows: u16) -> Result<Self> {
        let pty_system = native_pty_system();
        let pair = pty_system.openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;

        let shell = shell_override
            .map(ToOwned::to_owned)
            .or_else(|| std::env::var("SHELL").ok())
            .unwrap_or_else(|| "/bin/sh".to_string());

        let mut cmd = CommandBuilder::new(&shell);
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let _child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("failed to spawn shell '{shell}'"))?;
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let wake_cb: WakeCallback = Arc::new(Mutex::new(None));
        let listener = TermListener {
            wake_cb: Arc::clone(&wake_cb),
        };
        let dims = SimpleDims {
            cols: cols as usize,
            rows: rows as usize,
        };
        let term = Arc::new(FairMutex::new(Term::new(
            TermConfig::default(),
            &dims,
            listener,
        )));

        let term_bg = Arc::clone(&term);
        let wake_bg = Arc::clone(&wake_cb);
        thread::Builder::new()
            .name("vsc-pty-reader".to_string())
            .spawn(move || {
                let mut parser: Processor = Processor::new();
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            {
                                let mut t = term_bg.lock();
                                parser.advance(&mut *t, &buf[..n]);
                            }
                            if let Some(cb) = wake_bg.lock().as_ref() {
                                cb();
                            }
                        }
                    }
                }
            })?;

        Ok(Self {
            term,
            writer: Arc::new(Mutex::new(writer)),
            master: Arc::new(Mutex::new(pair.master)),
            wake_cb,
            cols: Arc::new(Mutex::new(cols)),
            rows: Arc::new(Mutex::new(rows)),
        })
    }

    pub fn set_wake_callback(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        *self.wake_cb.lock() = Some(cb);
    }

    pub fn write_bytes(&self, bytes: &[u8]) -> Result<()> {
        let mut w = self.writer.lock();
        w.write_all(bytes)?;
        w.flush()?;
        Ok(())
    }

    pub fn run_command(&self, command: &str) -> Result<()> {
        let mut line = command.to_string();
        if !line.ends_with('\n') {
            line.push('\n');
        }
        self.write_bytes(line.as_bytes())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let cols = cols.max(10);
        let rows = rows.max(4);
        if *self.cols.lock() == cols && *self.rows.lock() == rows {
            return Ok(());
        }
        *self.cols.lock() = cols;
        *self.rows.lock() = rows;
        self.master.lock().resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        let dims = SimpleDims {
            cols: cols as usize,
            rows: rows as usize,
        };
        self.term.lock().resize(dims);
        Ok(())
    }

    pub fn snapshot(&self, default_fg: u32, default_bg: u32) -> TerminalSnapshot {
        let term = self.term.lock();
        let grid = term.grid();
        let rows = grid.screen_lines();
        let cols = grid.columns();
        let cursor = grid.cursor.point;

        let mut lines = Vec::with_capacity(rows);
        let mut cell_colors = Vec::with_capacity(rows);

        for r in 0..rows {
            let line_idx = Line(r as i32);
            let mut s = String::with_capacity(cols);
            let mut row_colors = Vec::with_capacity(cols);
            for c in 0..cols {
                let cell = &grid[Point::new(line_idx, Column(c))];
                let ch = if cell.c == '\0' { ' ' } else { cell.c };
                s.push(ch);
                let fg = ansi_to_rgba(cell.fg, default_fg);
                let bg = ansi_to_rgba(cell.bg, default_bg);
                row_colors.push((fg, bg));
            }
            lines.push(s);
            cell_colors.push(row_colors);
        }

        TerminalSnapshot {
            cols,
            rows,
            cursor_col: cursor.column.0,
            cursor_row: cursor.line.0.max(0) as usize,
            lines,
            cell_colors,
        }
    }
}

fn ansi_to_rgba(color: AnsiColor, default_color: u32) -> u32 {
    match color {
        AnsiColor::Spec(rgb) => {
            ((rgb.r as u32) << 24) | ((rgb.g as u32) << 16) | ((rgb.b as u32) << 8) | 0xff
        }
        AnsiColor::Named(named) => match named {
            NamedColor::Black => 0x131a1dff,
            NamedColor::Red | NamedColor::BrightRed => 0xff6767ff,
            NamedColor::Green | NamedColor::BrightGreen => 0x61ffcaff,
            NamedColor::Yellow | NamedColor::BrightYellow => 0xffca85ff,
            NamedColor::Blue | NamedColor::BrightBlue => 0x7495ddff,
            NamedColor::Magenta | NamedColor::BrightMagenta => 0xa277ffff,
            NamedColor::Cyan | NamedColor::BrightCyan => 0x5bb9d6ff,
            NamedColor::White | NamedColor::BrightWhite => 0xdde2e3ff,
            NamedColor::Foreground | NamedColor::BrightForeground => default_color,
            NamedColor::Background => default_color,
            _ => default_color,
        },
        AnsiColor::Indexed(idx) => match idx {
            0 => 0x131a1dff,
            1 | 9 => 0xff6767ff,
            2 | 10 => 0x61ffcaff,
            3 | 11 => 0xffca85ff,
            4 | 12 => 0x7495ddff,
            5 | 13 => 0xa277ffff,
            6 | 14 => 0x5bb9d6ff,
            7 | 15 => 0xdde2e3ff,
            _ => default_color,
        },
    }
}

pub fn build_run_command(file_path: &Path, workspace_root: &Path) -> Option<String> {
    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    let quoted = format!("'{}'", file_path.display().to_string().replace('\'', "'\\''"));
    match ext.as_str() {
        "rs" => {
            if has_cargo_manifest(file_path, workspace_root) {
                Some("cargo run".to_string())
            } else {
                Some(format!("rustc {quoted} -o /tmp/vsc_rust_run && /tmp/vsc_rust_run"))
            }
        }
        "py" => Some(format!("python3 {quoted}")),
        "sh" | "bash" => Some(format!("bash {quoted}")),
        "js" => Some(format!("node {quoted}")),
        "ts" => Some(format!("bun run {quoted}")),
        "c" => Some(format!("cc {quoted} -o /tmp/vsc_c_run && /tmp/vsc_c_run")),
        _ => None,
    }
}

fn has_cargo_manifest(file_path: &Path, workspace_root: &Path) -> bool {
    let mut cur = file_path.parent();
    while let Some(dir) = cur {
        if dir.join("Cargo.toml").exists() {
            return true;
        }
        if dir == workspace_root {
            break;
        }
        cur = dir.parent();
    }
    workspace_root.join("Cargo.toml").exists()
}
