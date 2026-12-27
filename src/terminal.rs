//! Embedded interactive PTY terminal (runs `$SHELL` / `zsh` on Unix).
//!
//! Includes a compact VT/ANSI screen buffer with scrollback, SGR color parsing
//! (16-color, 256-color, and 24-bit truecolor), cursor positioning, and clean
//! process teardown on drop.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const MAX_SCROLLBACK: usize = 1000;

/// Single styled terminal cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cell {
    ch: char,
    fg: Option<u32>,
    bold: bool,
    dim: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self { ch: ' ', fg: None, bold: false, dim: false }
    }
}

/// Coalesced styled span within a rendered terminal row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermSpan {
    pub text: String,
    pub fg: Option<u32>,
    pub bold: bool,
    pub dim: bool,
}

/// Snapshot of visible rows plus cursor position for GPUI rendering.
#[derive(Clone, Debug)]
pub struct TermSnapshot {
    pub rows: Vec<Vec<TermSpan>>,
    /// Visible `(row, col)` cursor position when `scroll_offset == 0`.
    pub cursor: Option<(usize, usize)>,
    pub max_scroll: usize,
    pub shell_name: String,
    pub alive: bool,
}

/// Compact ANSI/CSI state machine feeding a grid + scrollback buffer.
pub struct TermScreen {
    rows: usize,
    cols: usize,
    grid: Vec<Vec<Cell>>,
    scrollback: VecDeque<Vec<Cell>>,
    cur_r: usize,
    cur_c: usize,
    fg: Option<u32>,
    bold: bool,
    dim: bool,
    state: ParseState,
    params: Vec<u8>,
    osc_esc: bool,
    /// When true, `\x1b[2J` already cleared the screen; keep prompt redraw tidy.
    pending_wrap: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParseState {
    Ground,
    Esc,
    Csi,
    Osc,
    Charset,
}

impl TermScreen {
    pub fn new(rows: usize, cols: usize) -> Self {
        let rows = rows.max(4);
        let cols = cols.max(20);
        Self {
            rows,
            cols,
            grid: vec![vec![Cell::default(); cols]; rows],
            scrollback: VecDeque::new(),
            cur_r: 0,
            cur_c: 0,
            fg: None,
            bold: false,
            dim: false,
            state: ParseState::Ground,
            params: Vec::new(),
            osc_esc: false,
            pending_wrap: false,
        }
    }

    pub fn resize(&mut self, rows: usize, cols: usize) {
        let rows = rows.max(4);
        let cols = cols.max(20);
        if rows == self.rows && cols == self.cols {
            return;
        }
        for line in &mut self.grid {
            line.resize(cols, Cell::default());
        }
        if rows > self.rows {
            self.grid.resize(rows, vec![Cell::default(); cols]);
        } else {
            // Preserve the bottom-most lines including the cursor when shrinking.
            let drop = (self.rows - rows).min(self.cur_r);
            for _ in 0..drop {
                if let Some(top) = self.grid.first().cloned() {
                    self.push_scrollback(top);
                }
                self.grid.remove(0);
            }
            self.grid.truncate(rows);
            self.cur_r = self.cur_r.saturating_sub(drop);
        }
        self.rows = rows;
        self.cols = cols;
        self.cur_r = self.cur_r.min(rows - 1);
        self.cur_c = self.cur_c.min(cols - 1);
        self.pending_wrap = false;
    }

    pub fn clear(&mut self) {
        for r in &mut self.grid {
            r.fill(Cell::default());
        }
        self.scrollback.clear();
        self.cur_r = 0;
        self.cur_c = 0;
        self.pending_wrap = false;
    }

    fn push_scrollback(&mut self, line: Vec<Cell>) {
        // Trim trailing blank cells to keep memory tiny.
        let mut end = line.len();
        while end > 0 && line[end - 1].ch == ' ' && line[end - 1].fg.is_none() {
            end -= 1;
        }
        self.scrollback.push_back(line[..end].to_vec());
        if self.scrollback.len() > MAX_SCROLLBACK {
            self.scrollback.pop_front();
        }
    }

    fn line_feed(&mut self) {
        self.pending_wrap = false;
        if self.cur_r + 1 < self.rows {
            self.cur_r += 1;
        } else {
            let top = self.grid.remove(0);
            self.push_scrollback(top);
            self.grid.push(vec![Cell::default(); self.cols]);
        }
    }

    fn put_char(&mut self, ch: char) {
        if self.pending_wrap {
            self.cur_c = 0;
            self.line_feed();
        }
        if self.cur_r < self.rows && self.cur_c < self.cols {
            self.grid[self.cur_r][self.cur_c] = Cell {
                ch,
                fg: self.fg,
                bold: self.bold,
                dim: self.dim,
            };
        }
        if self.cur_c + 1 < self.cols {
            self.cur_c += 1;
        } else {
            self.pending_wrap = true;
        }
    }

    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        for ch in text.chars() {
            self.feed_char(ch);
        }
    }

    fn feed_char(&mut self, ch: char) {
        match self.state {
            ParseState::Ground => match ch {
                '\x1b' => self.state = ParseState::Esc,
                '\r' => {
                    self.cur_c = 0;
                    self.pending_wrap = false;
                }
                '\n' | '\x0b' | '\x0c' => self.line_feed(),
                '\x08' => {
                    self.pending_wrap = false;
                    self.cur_c = self.cur_c.saturating_sub(1);
                }
                '\t' => {
                    self.pending_wrap = false;
                    let next = ((self.cur_c / 8) + 1) * 8;
                    self.cur_c = next.min(self.cols - 1);
                }
                '\x07' => {}
                c if c.is_control() => {}
                c => self.put_char(c),
            },
            ParseState::Esc => match ch {
                '[' => {
                    self.params.clear();
                    self.state = ParseState::Csi;
                }
                ']' | 'P' | '_' | '^' | 'X' => {
                    self.osc_esc = false;
                    self.state = ParseState::Osc;
                }
                '(' | ')' | '*' | '+' | '%' | '#' => {
                    self.state = ParseState::Charset;
                }
                'M' => {
                    // Reverse index.
                    self.pending_wrap = false;
                    if self.cur_r > 0 {
                        self.cur_r -= 1;
                    } else {
                        self.grid.pop();
                        self.grid.insert(0, vec![Cell::default(); self.cols]);
                    }
                    self.state = ParseState::Ground;
                }
                'c' => {
                    self.clear();
                    self.fg = None;
                    self.bold = false;
                    self.dim = false;
                    self.state = ParseState::Ground;
                }
                _ => self.state = ParseState::Ground,
            },
            ParseState::Charset => {
                self.state = ParseState::Ground;
            }
            ParseState::Osc => {
                if ch == '\x07' {
                    self.state = ParseState::Ground;
                } else if self.osc_esc && ch == '\\' {
                    self.osc_esc = false;
                    self.state = ParseState::Ground;
                } else {
                    self.osc_esc = ch == '\x1b';
                }
            }
            ParseState::Csi => {
                let b = ch as u32;
                if (0x40..=0x7e).contains(&b) {
                    let params = String::from_utf8_lossy(&self.params).into_owned();
                    self.dispatch_csi(&params, ch);
                    self.params.clear();
                    self.state = ParseState::Ground;
                } else if self.params.len() < 128 && b < 0x80 {
                    self.params.push(b as u8);
                }
            }
        }
    }

    fn dispatch_csi(&mut self, raw: &str, final_ch: char) {
        // Ignore DEC private mode sequences (`?2004h`, `?25l`, etc.) and secondary modifiers (`>q`).
        if raw.starts_with('?') || raw.starts_with('>') || raw.starts_with('<') || raw.starts_with('=') {
            return;
        }
        let nums: Vec<usize> = if raw.is_empty() {
            Vec::new()
        } else {
            raw.split(';')
                .map(|p| p.trim().parse::<usize>().unwrap_or(0))
                .collect()
        };
        let p0 = |default: usize| nums.first().copied().filter(|&v| v > 0).unwrap_or(default);
        let p1 = |default: usize| nums.get(1).copied().filter(|&v| v > 0).unwrap_or(default);

        match final_ch {
            'm' => self.apply_sgr(&nums),
            'A' => {
                self.pending_wrap = false;
                self.cur_r = self.cur_r.saturating_sub(p0(1));
            }
            'B' => {
                self.pending_wrap = false;
                self.cur_r = (self.cur_r + p0(1)).min(self.rows - 1);
            }
            'C' => {
                self.pending_wrap = false;
                self.cur_c = (self.cur_c + p0(1)).min(self.cols - 1);
            }
            'D' => {
                self.pending_wrap = false;
                self.cur_c = self.cur_c.saturating_sub(p0(1));
            }
            'E' => {
                self.pending_wrap = false;
                self.cur_r = (self.cur_r + p0(1)).min(self.rows - 1);
                self.cur_c = 0;
            }
            'F' => {
                self.pending_wrap = false;
                self.cur_r = self.cur_r.saturating_sub(p0(1));
                self.cur_c = 0;
            }
            'G' => {
                self.pending_wrap = false;
                self.cur_c = p0(1).saturating_sub(1).min(self.cols - 1);
            }
            'd' => {
                self.pending_wrap = false;
                self.cur_r = p0(1).saturating_sub(1).min(self.rows - 1);
            }
            'H' | 'f' => {
                self.pending_wrap = false;
                self.cur_r = p0(1).saturating_sub(1).min(self.rows - 1);
                self.cur_c = p1(1).saturating_sub(1).min(self.cols - 1);
            }
            'J' => {
                self.pending_wrap = false;
                match nums.first().copied().unwrap_or(0) {
                    0 => {
                        for c in self.cur_c..self.cols {
                            self.grid[self.cur_r][c] = Cell::default();
                        }
                        for r in (self.cur_r + 1)..self.rows {
                            self.grid[r].fill(Cell::default());
                        }
                    }
                    1 => {
                        for r in 0..self.cur_r {
                            self.grid[r].fill(Cell::default());
                        }
                        for c in 0..=self.cur_c.min(self.cols - 1) {
                            self.grid[self.cur_r][c] = Cell::default();
                        }
                    }
                    2 => {
                        for r in &mut self.grid {
                            r.fill(Cell::default());
                        }
                    }
                    3 => {
                        self.scrollback.clear();
                    }
                    _ => {}
                }
            }
            'K' => {
                self.pending_wrap = false;
                match nums.first().copied().unwrap_or(0) {
                    0 => {
                        for c in self.cur_c..self.cols {
                            self.grid[self.cur_r][c] = Cell::default();
                        }
                    }
                    1 => {
                        for c in 0..=self.cur_c.min(self.cols - 1) {
                            self.grid[self.cur_r][c] = Cell::default();
                        }
                    }
                    2 => self.grid[self.cur_r].fill(Cell::default()),
                    _ => {}
                }
            }
            'P' => {
                // Delete N characters at cursor, shifting left.
                let n = p0(1).min(self.cols.saturating_sub(self.cur_c));
                let row = &mut self.grid[self.cur_r];
                for _ in 0..n {
                    if self.cur_c < row.len() {
                        row.remove(self.cur_c);
                        row.push(Cell::default());
                    }
                }
            }
            '@' => {
                // Insert N blank characters at cursor.
                let n = p0(1).min(self.cols.saturating_sub(self.cur_c));
                let row = &mut self.grid[self.cur_r];
                for _ in 0..n {
                    row.insert(self.cur_c, Cell::default());
                    row.pop();
                }
            }
            'X' => {
                // Erase N characters at cursor without shifting.
                let n = p0(1);
                let end = (self.cur_c + n).min(self.cols);
                for c in self.cur_c..end {
                    self.grid[self.cur_r][c] = Cell::default();
                }
            }
            'L' => {
                // Insert N blank lines at cursor row.
                let n = p0(1).min(self.rows.saturating_sub(self.cur_r));
                for _ in 0..n {
                    self.grid.pop();
                    self.grid.insert(self.cur_r, vec![Cell::default(); self.cols]);
                }
            }
            'M' => {
                // Delete N lines at cursor row.
                let n = p0(1).min(self.rows.saturating_sub(self.cur_r));
                for _ in 0..n {
                    if self.cur_r < self.grid.len() {
                        self.grid.remove(self.cur_r);
                        self.grid.push(vec![Cell::default(); self.cols]);
                    }
                }
            }
            _ => {}
        }
    }

    fn apply_sgr(&mut self, nums: &[usize]) {
        if nums.is_empty() {
            self.fg = None;
            self.bold = false;
            self.dim = false;
            return;
        }
        let mut i = 0;
        while i < nums.len() {
            match nums[i] {
                0 => {
                    self.fg = None;
                    self.bold = false;
                    self.dim = false;
                }
                1 => self.bold = true,
                2 => self.dim = true,
                22 => {
                    self.bold = false;
                    self.dim = false;
                }
                30..=37 => self.fg = Some(ansi16_color(nums[i] - 30)),
                39 => self.fg = None,
                90..=97 => self.fg = Some(ansi16_color(nums[i] - 90 + 8)),
                38 => {
                    if i + 2 < nums.len() && nums[i + 1] == 5 {
                        self.fg = Some(ansi256_color(nums[i + 2]));
                        i += 2;
                    } else if i + 4 < nums.len() && nums[i + 1] == 2 {
                        let r = nums[i + 2].min(255) as u32;
                        let g = nums[i + 3].min(255) as u32;
                        let b = nums[i + 4].min(255) as u32;
                        self.fg = Some((r << 16) | (g << 8) | b);
                        i += 4;
                    }
                }
                48 => {
                    if i + 2 < nums.len() && nums[i + 1] == 5 {
                        i += 2;
                    } else if i + 4 < nums.len() && nums[i + 1] == 2 {
                        i += 4;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    pub fn snapshot(&self, scroll_offset: usize, shell_name: String, alive: bool) -> TermSnapshot {
        // Compute active bottom row so initial zsh prompt sits nicely without blank bottom void.
        let mut last_non_empty = self.cur_r;
        for (r, row) in self.grid.iter().enumerate() {
            if row.iter().any(|c| c.ch != ' ') {
                last_non_empty = last_non_empty.max(r);
            }
        }
        let active_rows = (last_non_empty + 1).min(self.rows);
        let total = self.scrollback.len() + active_rows;
        let max_scroll = total.saturating_sub(self.rows);
        let off = scroll_offset.min(max_scroll);

        // Slice the trailing `rows` lines ending at `total - off`.
        let end = total.saturating_sub(off);
        let start = end.saturating_sub(self.rows);
        let mut out_rows = Vec::with_capacity(self.rows);
        let mut cursor_pos = None;

        for idx in start..end {
            if idx < self.scrollback.len() {
                out_rows.push(coalesce_row(&self.scrollback[idx]));
            } else {
                let gr = idx - self.scrollback.len();
                let out_r = out_rows.len();
                if off == 0 && gr == self.cur_r {
                    cursor_pos = Some((out_r, self.cur_c));
                }
                out_rows.push(coalesce_row(&self.grid[gr]));
            }
        }

        TermSnapshot { rows: out_rows, cursor: cursor_pos, max_scroll, shell_name, alive }
    }
}

fn coalesce_row(row: &[Cell]) -> Vec<TermSpan> {
    let mut end = row.len();
    while end > 0 && row[end - 1].ch == ' ' {
        end -= 1;
    }
    let mut spans: Vec<TermSpan> = Vec::new();
    for cell in &row[..end] {
        if let Some(last) = spans.last_mut()
            && last.fg == cell.fg
            && last.bold == cell.bold
            && last.dim == cell.dim
        {
            last.text.push(cell.ch);
        } else {
            let mut text = String::new();
            text.push(cell.ch);
            spans.push(TermSpan { text, fg: cell.fg, bold: cell.bold, dim: cell.dim });
        }
    }
    spans
}

fn ansi16_color(idx: usize) -> u32 {
    const PALETTE: [u32; 16] = [
        0x4c4f56, 0xf07178, 0xc3e88d, 0xffcb6b,
        0x82aaff, 0xc792ea, 0x89ddff, 0xd0d7de,
        0x6f7681, 0xff8b92, 0xd4f2a4, 0xffd98a,
        0x9cc0ff, 0xd7abff, 0xa2e7ff, 0xffffff,
    ];
    PALETTE[idx.min(15)]
}

fn ansi256_color(n: usize) -> u32 {
    if n < 16 {
        return ansi16_color(n);
    }
    if n >= 232 {
        let v = (8 + (n - 232) * 10).min(255) as u32;
        return (v << 16) | (v << 8) | v;
    }
    let idx = n - 16;
    let r = idx / 36;
    let g = (idx % 36) / 6;
    let b = idx % 6;
    let chan = |v: usize| -> u32 { if v == 0 { 0 } else { (55 + v * 40) as u32 } };
    (chan(r) << 16) | (chan(g) << 8) | chan(b)
}

/// Resolves the preferred interactive Unix shell (prefers `zsh` when available).
pub fn default_shell() -> String {
    if let Ok(sh) = std::env::var("SHELL")
        && !sh.trim().is_empty()
        && Path::new(&sh).is_file()
    {
        return sh;
    }
    for candidate in ["/usr/bin/zsh", "/bin/zsh", "/usr/bin/bash", "/bin/bash", "/bin/sh"] {
        if Path::new(candidate).is_file() {
            return candidate.to_owned();
        }
    }
    "/bin/sh".to_owned()
}

/// Shell quote helper for Unix `cd` injection.
#[cfg(unix)]
fn unix_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Replaces bare `fastfetch`/`neofetch`/`pfetch` startup commands with `:` so
/// interactive embedded shells stay clean without editing the user's `~/.zshrc`.
/// Keeps `alias ...` definitions intact so running them manually still works.
#[cfg(any(unix, test))]
fn strip_startup_fetch_lines(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let trimmed = line.trim_start();
        let is_fetch_cmd = ["fastfetch", "neofetch", "pfetch"].iter().any(|name| {
            trimmed
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t', ';']))
        });
        if is_fetch_cmd {
            let indent_len = line.len() - trimmed.len();
            out.push_str(&line[..indent_len]);
            out.push_str(": # skipped by RSCode\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Builds a temporary `ZDOTDIR` that loads the user's `.zshenv`/`.zshrc`
/// with startup `fastfetch`/`neofetch`/`pfetch` calls skipped.
#[cfg(unix)]
fn prepare_zsh_zdotdir() -> Option<std::path::PathBuf> {
    let orig_dir = std::env::var_os("ZDOTDIR")
        .map(std::path::PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| Some(crate::platform::home_dir()))?;
    let real_zshrc = orig_dir.join(".zshrc");
    if !real_zshrc.is_file() {
        return None;
    }
    let raw = std::fs::read_to_string(&real_zshrc).ok()?;
    let filtered = strip_startup_fetch_lines(&raw);
    let tmp_dir = std::env::temp_dir().join(format!("rscode-zdotdir-{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).ok()?;
    let orig_q = unix_quote(&orig_dir.to_string_lossy());
    let wrapper = format!(
        "export ZDOTDIR={orig_q}\n\
         {filtered}\n"
    );
    std::fs::write(tmp_dir.join(".zshrc"), wrapper).ok()?;
    let zshenv = format!("[[ -f {orig_q}/.zshenv ]] && source {orig_q}/.zshenv\n");
    std::fs::write(tmp_dir.join(".zshenv"), zshenv).ok()?;
    Some(tmp_dir)
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::unix::io::FromRawFd;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    pub struct PtyTerminal {
        master_fd: libc::c_int,
        writer: Mutex<File>,
        child: Mutex<Option<Child>>,
        screen: Arc<Mutex<TermScreen>>,
        dirty: Arc<AtomicBool>,
        alive: Arc<AtomicBool>,
        shell_name: String,
    }

    impl PtyTerminal {
        pub fn spawn(cwd: &Path, rows: usize, cols: usize) -> anyhow::Result<Self> {
            let shell = default_shell();
            let shell_name = Path::new(&shell)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "sh".into());

            let mut master_fd: libc::c_int = -1;
            let mut slave_fd: libc::c_int = -1;
            let ws = libc::winsize {
                ws_row: rows.max(4) as u16,
                ws_col: cols.max(20) as u16,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            let rc = unsafe {
                libc::openpty(
                    &mut master_fd,
                    &mut slave_fd,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &ws,
                )
            };
            if rc != 0 {
                return Err(anyhow::anyhow!("openpty failed: {}", std::io::Error::last_os_error()));
            }
            unsafe {
                libc::fcntl(master_fd, libc::F_SETFD, libc::FD_CLOEXEC);
                libc::fcntl(slave_fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }

            let mut cmd = Command::new(&shell);
            cmd.arg("-i")
                .current_dir(cwd)
                .env("TERM", "xterm-256color")
                .env("COLORTERM", "truecolor")
                .env("TERM_PROGRAM", "rscode")
                .env("RSCODE_TERMINAL", "1")
                .stdin(unsafe { Stdio::from_raw_fd(libc::dup(slave_fd)) })
                .stdout(unsafe { Stdio::from_raw_fd(libc::dup(slave_fd)) })
                .stderr(unsafe { Stdio::from_raw_fd(libc::dup(slave_fd)) });
            if shell_name == "zsh"
                && let Some(zdot) = prepare_zsh_zdotdir()
            {
                cmd.env("ZDOTDIR", zdot);
            }

            unsafe {
                cmd.pre_exec(move || {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    let _ = libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                    Ok(())
                });
            }

            let child_res = cmd.spawn();
            unsafe {
                libc::close(slave_fd);
            }
            let child = match child_res {
                Ok(c) => c,
                Err(e) => {
                    unsafe {
                        libc::close(master_fd);
                    }
                    return Err(e.into());
                }
            };

            let reader_fd = unsafe { libc::dup(master_fd) };
            let writer_file = unsafe { File::from_raw_fd(master_fd) };
            let mut reader_file = unsafe { File::from_raw_fd(reader_fd) };

            let screen = Arc::new(Mutex::new(TermScreen::new(rows, cols)));
            let dirty = Arc::new(AtomicBool::new(true));
            let alive = Arc::new(AtomicBool::new(true));

            let scr = screen.clone();
            let drt = dirty.clone();
            let alv = alive.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                loop {
                    match reader_file.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if let Ok(mut s) = scr.lock() {
                                s.feed_bytes(&buf[..n]);
                            }
                            drt.store(true, Ordering::Release);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                alv.store(false, Ordering::Release);
                drt.store(true, Ordering::Release);
            });

            Ok(Self {
                master_fd,
                writer: Mutex::new(writer_file),
                child: Mutex::new(Some(child)),
                screen,
                dirty,
                alive,
                shell_name,
            })
        }

        pub fn write_bytes(&self, data: &[u8]) {
            if let Ok(mut w) = self.writer.lock() {
                let _ = w.write_all(data);
                let _ = w.flush();
            }
        }

        pub fn cd_to(&self, dir: &Path) {
            let cmd = format!(" cd {}\r", unix_quote(&dir.to_string_lossy()));
            self.write_bytes(cmd.as_bytes());
        }

        pub fn resize(&self, rows: usize, cols: usize) {
            let rows = rows.max(4);
            let cols = cols.max(20);
            if let Ok(mut s) = self.screen.lock() {
                s.resize(rows, cols);
            }
            let ws = libc::winsize {
                ws_row: rows as u16,
                ws_col: cols as u16,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            unsafe {
                let _ = libc::ioctl(self.master_fd, libc::TIOCSWINSZ as _, &ws);
            }
        }

        pub fn clear(&self) {
            if let Ok(mut s) = self.screen.lock() {
                s.clear();
            }
            // Ask shell to redraw prompt cleanly after clearing screen.
            self.write_bytes(b"\x0c");
            self.dirty.store(true, Ordering::Release);
        }

        pub fn take_dirty(&self) -> bool {
            self.dirty.swap(false, Ordering::AcqRel)
        }

        pub fn is_alive(&self) -> bool {
            self.alive.load(Ordering::Acquire)
        }

        pub fn snapshot(&self, scroll_offset: usize) -> TermSnapshot {
            let alive = self.is_alive();
            self.screen
                .lock()
                .map(|s| s.snapshot(scroll_offset, self.shell_name.clone(), alive))
                .unwrap_or_else(|_| TermSnapshot {
                    rows: Vec::new(),
                    cursor: None,
                    max_scroll: 0,
                    shell_name: self.shell_name.clone(),
                    alive,
                })
        }
    }

    impl Drop for PtyTerminal {
        fn drop(&mut self) {
            if let Ok(mut guard) = self.child.lock()
                && let Some(mut child) = guard.take()
            {
                let pid = child.id() as i32;
                unsafe {
                    libc::kill(-pid, libc::SIGHUP);
                }
                for _ in 0..10 {
                    if let Ok(Some(_)) = child.try_wait() {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

#[cfg(unix)]
pub use imp::PtyTerminal;

#[cfg(not(unix))]
pub struct PtyTerminal;

#[cfg(not(unix))]
impl PtyTerminal {
    pub fn spawn(_cwd: &Path, _rows: usize, _cols: usize) -> anyhow::Result<Self> {
        Err(anyhow::anyhow!("Embedded PTY is Unix-only"))
    }
    pub fn write_bytes(&self, _data: &[u8]) {}
    pub fn cd_to(&self, _dir: &Path) {}
    pub fn resize(&self, _rows: usize, _cols: usize) {}
    pub fn clear(&self) {}
    pub fn take_dirty(&self) -> bool {
        false
    }
    pub fn is_alive(&self) -> bool {
        false
    }
    pub fn snapshot(&self, _scroll_offset: usize) -> TermSnapshot {
        TermSnapshot { rows: Vec::new(), cursor: None, max_scroll: 0, shell_name: "shell".into(), alive: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ansi_colors_osc_and_cr_overwrite() {
        let mut s = TermScreen::new(10, 40);
        s.feed_bytes(b"\x1b]0;window title\x07\x1b[32mhello\x1b[0m\r\x1b[31mhi\x1b[K\r\nworld");
        let snap = s.snapshot(0, "zsh".into(), true);
        assert_eq!(snap.rows[0].len(), 1);
        assert_eq!(snap.rows[0][0].text, "hi");
        assert_eq!(snap.rows[0][0].fg, Some(0xf07178));
        assert_eq!(snap.rows[1][0].text, "world");
        assert_eq!(snap.cursor, Some((1, 5)));
    }

    #[test]
    fn handles_cursor_movement_and_clear() {
        let mut s = TermScreen::new(6, 20);
        s.feed_bytes(b"abcdef\x1b[3DX");
        let snap = s.snapshot(0, "zsh".into(), true);
        assert_eq!(snap.rows[0][0].text, "abcXef");
        s.feed_bytes(b"\x1b[2J\x1b[Hok");
        let snap2 = s.snapshot(0, "zsh".into(), true);
        assert_eq!(snap2.rows[0][0].text, "ok");
        assert_eq!(snap2.cursor, Some((0, 2)));
    }

    #[test]
    fn ignores_private_modes_and_handles_scrollback() {
        let mut s = TermScreen::new(4, 20);
        s.feed_bytes(b"\x1b[?2004h\x1b[?25hl1\r\nl2\r\nl3\r\nl4\r\nl5");
        let snap = s.snapshot(0, "zsh".into(), true);
        assert_eq!(snap.max_scroll, 1);
        assert_eq!(snap.rows[0][0].text, "l2");
        assert_eq!(snap.rows[3][0].text, "l5");
    }

    #[test]
    fn skips_startup_fastfetch_but_keeps_aliases() {
        let input = "alias fastfetch='fastfetch --logo foo'\nfastfetch --logo bar\n  neofetch\nexport PROMPT='hi '\n";
        let out = strip_startup_fetch_lines(input);
        assert!(out.contains("alias fastfetch='fastfetch --logo foo'"));
        assert!(!out.contains("fastfetch --logo bar"));
        assert!(!out.contains("\n  neofetch\n"));
        assert!(out.contains("export PROMPT='hi '"));
    }
}
