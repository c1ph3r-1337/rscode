use anyhow::{Context, Result};
use ropey::Rope;
use std::borrow::Cow;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditOp {
    pub byte_range: Range<usize>,
    pub old_text: String,
    pub new_text: String,
}

#[derive(Clone, Debug)]
struct EditGroup {
    ops: Vec<EditOp>,
    timestamp: Instant,
    coalesce_key: Option<CoalesceKind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoalesceKind {
    Insert,
    Backspace,
}

/// Pure-Rust rope-backed text buffer with O(log N) edits and coalesced undo/redo.
pub struct TextBuffer {
    rope: Rope,
    file_path: Option<PathBuf>,
    dirty: bool,
    version: u64,
    undo_stack: Vec<EditGroup>,
    redo_stack: Vec<EditGroup>,
}

impl Default for TextBuffer {
    fn default() -> Self {
        Self::from_str("")
    }
}

impl TextBuffer {
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            file_path: None,
            dirty: false,
            version: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        let bytes = fs::read(path)
            .with_context(|| format!("failed to read file {}", path.display()))?;
        let text = String::from_utf8(bytes)
            .with_context(|| format!("file is not valid UTF-8: {}", path.display()))?;
        Ok(Self {
            rope: Rope::from_str(&text),
            file_path: Some(path.to_path_buf()),
            dirty: false,
            version: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        })
    }

    pub fn save(&mut self) -> Result<()> {
        let path = self
            .file_path
            .as_ref()
            .context("cannot save buffer without file path")?;
        let tmp_path = path.with_extension("vsc_tmp_save");
        let mut out = String::with_capacity(self.len_bytes());
        for chunk in self.rope.chunks() {
            out.push_str(chunk);
        }
        fs::write(&tmp_path, out.as_bytes())
            .with_context(|| format!("failed to write temp file {}", tmp_path.display()))?;
        fs::rename(&tmp_path, path)
            .with_context(|| format!("failed to rename temp file to {}", path.display()))?;
        self.dirty = false;
        Ok(())
    }

    pub fn save_as(&mut self, path: PathBuf) -> Result<()> {
        self.file_path = Some(path);
        self.save()
    }

    pub fn file_path(&self) -> Option<&Path> {
        self.file_path.as_deref()
    }

    pub fn set_file_path(&mut self, path: Option<PathBuf>) {
        self.file_path = path;
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn len_lines(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn slice_bytes(&self, range: Range<usize>) -> String {
        let clamped = self.clamp_range(range);
        let start_char = self.rope.byte_to_char(clamped.start);
        let end_char = self.rope.byte_to_char(clamped.end);
        self.rope.slice(start_char..end_char).to_string()
    }

    /// Returns the line text without its trailing `\n` or `\r\n`.
    pub fn line_str(&self, line_idx: usize) -> Cow<'_, str> {
        if line_idx >= self.rope.len_lines() {
            return Cow::Borrowed("");
        }
        let slice = self.rope.line(line_idx);
        let raw: Cow<'_, str> = match slice.as_str() {
            Some(s) => Cow::Borrowed(s),
            None => Cow::Owned(slice.to_string()),
        };
        let trimmed_len = raw
            .strip_suffix("\r\n")
            .or_else(|| raw.strip_suffix('\n'))
            .or_else(|| raw.strip_suffix('\r'))
            .map(|s| s.len())
            .unwrap_or(raw.len());
        match raw {
            Cow::Borrowed(s) => Cow::Borrowed(&s[..trimmed_len]),
            Cow::Owned(mut s) => {
                s.truncate(trimmed_len);
                Cow::Owned(s)
            }
        }
    }

    /// Returns the byte range of `line_idx` excluding trailing line break.
    pub fn line_content_byte_range(&self, line_idx: usize) -> Range<usize> {
        if self.rope.len_lines() == 0 {
            return 0..0;
        }
        let line_idx = line_idx.min(self.rope.len_lines().saturating_sub(1));
        let start = self.rope.line_to_byte(line_idx);
        let content_len = self.line_str(line_idx).len();
        start..(start + content_len)
    }

    pub fn clamp_to_char_boundary(&self, byte_idx: usize) -> usize {
        let clamped = byte_idx.min(self.rope.len_bytes());
        let char_idx = self.rope.byte_to_char(clamped);
        let back = self.rope.char_to_byte(char_idx);
        if back <= clamped {
            back
        } else {
            self.rope.char_to_byte(char_idx.saturating_sub(1))
        }
    }

    pub fn clamp_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.clamp_to_char_boundary(range.start.min(range.end));
        let end = self.clamp_to_char_boundary(range.end.max(range.start));
        start..end
    }

    pub fn byte_to_line_col_byte(&self, byte_idx: usize) -> (usize, usize) {
        let clamped = self.clamp_to_char_boundary(byte_idx);
        let line = self.rope.byte_to_line(clamped);
        let line_start = self.rope.line_to_byte(line);
        let line_range = self.line_content_byte_range(line);
        let col = clamped.min(line_range.end).saturating_sub(line_start);
        (line, col)
    }

    pub fn line_col_byte_to_byte(&self, line_idx: usize, col_byte: usize) -> usize {
        let range = self.line_content_byte_range(line_idx);
        let target = range.start + col_byte.min(range.len());
        self.clamp_to_char_boundary(target)
    }

    /// Apply a batch of non-overlapping edits (sorted or unsorted). Returns applied ops.
    pub fn apply_edits(&mut self, mut edits: Vec<(Range<usize>, String)>) {
        if edits.is_empty() {
            return;
        }
        // Apply from end to start so earlier byte offsets stay valid.
        edits.sort_by_key(|a| std::cmp::Reverse(a.0.start));
        let mut ops = Vec::with_capacity(edits.len());
        let now = Instant::now();

        let is_single_insert = edits.len() == 1
            && edits[0].0.is_empty()
            && edits[0].1.len() <= 4
            && !edits[0].1.contains('\n');
        let is_single_backspace =
            edits.len() == 1 && !edits[0].0.is_empty() && edits[0].1.is_empty() && edits[0].0.len() <= 4;

        for (raw_range, new_text) in edits {
            let range = self.clamp_range(raw_range);
            let old_text = self.slice_bytes(range.clone());
            if old_text == new_text {
                continue;
            }
            let start_char = self.rope.byte_to_char(range.start);
            let end_char = self.rope.byte_to_char(range.end);
            self.rope.remove(start_char..end_char);
            if !new_text.is_empty() {
                self.rope.insert(start_char, &new_text);
            }
            ops.push(EditOp {
                byte_range: range,
                old_text,
                new_text,
            });
        }

        if ops.is_empty() {
            return;
        }

        self.redo_stack.clear();
        self.dirty = true;
        self.version += 1;

        let coalesce_key = if is_single_insert {
            Some(CoalesceKind::Insert)
        } else if is_single_backspace {
            Some(CoalesceKind::Backspace)
        } else {
            None
        };

        if let Some(kind) = coalesce_key
            && let Some(last) = self.undo_stack.last_mut()
            && last.coalesce_key == Some(kind)
            && now.duration_since(last.timestamp) < Duration::from_millis(450)
            && last.ops.len() == 1
            && ops.len() == 1
        {
            let prev = &mut last.ops[0];
            let curr = &ops[0];
            if kind == CoalesceKind::Insert
                && curr.byte_range.start == prev.byte_range.start + prev.new_text.len()
            {
                prev.new_text.push_str(&curr.new_text);
                last.timestamp = now;
                return;
            }
            if kind == CoalesceKind::Backspace && curr.byte_range.end == prev.byte_range.start {
                let mut combined_old = curr.old_text.clone();
                combined_old.push_str(&prev.old_text);
                prev.byte_range.start = curr.byte_range.start;
                prev.old_text = combined_old;
                last.timestamp = now;
                return;
            }
        }

        self.undo_stack.push(EditGroup {
            ops,
            timestamp: now,
            coalesce_key,
        });
    }

    pub fn edit(&mut self, byte_range: Range<usize>, insert: &str) {
        self.apply_edits(vec![(byte_range, insert.to_string())]);
    }

    /// Undo the most recent edit group; returns resulting primary cursor byte offset if undone.
    pub fn undo(&mut self) -> Option<usize> {
        let group = self.undo_stack.pop()?;
        let mut last_cursor = 0usize;
        // `group.ops` were recorded in reverse byte order; undo in reverse of recording order (ascending start)
        for op in group.ops.iter().rev() {
            let start = op.byte_range.start.min(self.rope.len_bytes());
            let end = (start + op.new_text.len()).min(self.rope.len_bytes());
            let start_char = self.rope.byte_to_char(start);
            let end_char = self.rope.byte_to_char(end);
            self.rope.remove(start_char..end_char);
            if !op.old_text.is_empty() {
                self.rope.insert(start_char, &op.old_text);
            }
            last_cursor = start + op.old_text.len();
        }
        self.redo_stack.push(group);
        self.dirty = true;
        self.version += 1;
        Some(last_cursor)
    }

    /// Redo the most recently undone edit group; returns resulting cursor byte offset if redone.
    pub fn redo(&mut self) -> Option<usize> {
        let group = self.redo_stack.pop()?;
        let mut last_cursor = 0usize;
        for op in &group.ops {
            let start = op.byte_range.start.min(self.rope.len_bytes());
            let end = op.byte_range.end.min(self.rope.len_bytes());
            let start_char = self.rope.byte_to_char(start);
            let end_char = self.rope.byte_to_char(end);
            self.rope.remove(start_char..end_char);
            if !op.new_text.is_empty() {
                self.rope.insert(start_char, &op.new_text);
            }
            last_cursor = start + op.new_text.len();
        }
        self.undo_stack.push(group);
        self.dirty = true;
        self.version += 1;
        Some(last_cursor)
    }

    pub fn find_all(&self, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
        if query.is_empty() {
            return Vec::new();
        }
        let haystack = self.text();
        let mut matches = Vec::new();
        if case_sensitive {
            let mut offset = 0;
            while let Some(pos) = haystack[offset..].find(query) {
                let start = offset + pos;
                let end = start + query.len();
                matches.push(start..end);
                offset = end.max(start + 1);
            }
        } else {
            let lower_haystack = haystack.to_lowercase();
            let lower_query = query.to_lowercase();
            let mut offset = 0;
            while let Some(pos) = lower_haystack[offset..].find(&lower_query) {
                let start = offset + pos;
                let end = start + lower_query.len();
                if haystack.is_char_boundary(start) && haystack.is_char_boundary(end) {
                    matches.push(start..end);
                }
                offset = end.max(start + 1);
            }
        }
        matches
    }
}
