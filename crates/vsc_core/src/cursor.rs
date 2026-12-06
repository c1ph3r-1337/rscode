use crate::buffer::TextBuffer;
use smallvec::SmallVec;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
    pub preferred_col: Option<usize>,
}

impl Selection {
    pub fn caret(offset: usize) -> Self {
        Self {
            anchor: offset,
            head: offset,
            preferred_col: None,
        }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Clone, Debug)]
pub struct SelectionSet {
    pub selections: SmallVec<[Selection; 4]>,
    pub primary: usize,
}

impl Default for SelectionSet {
    fn default() -> Self {
        let mut selections = SmallVec::new();
        selections.push(Selection::caret(0));
        Self {
            selections,
            primary: 0,
        }
    }
}

impl SelectionSet {
    pub fn single(selection: Selection) -> Self {
        let mut selections = SmallVec::new();
        selections.push(selection);
        Self {
            selections,
            primary: 0,
        }
    }

    pub fn primary(&self) -> Selection {
        self.selections[self.primary]
    }

    pub fn set_single(&mut self, selection: Selection) {
        self.selections.clear();
        self.selections.push(selection);
        self.primary = 0;
    }

    pub fn clamp(&mut self, buffer: &TextBuffer) {
        for sel in &mut self.selections {
            sel.anchor = buffer.clamp_to_char_boundary(sel.anchor);
            sel.head = buffer.clamp_to_char_boundary(sel.head);
        }
        self.merge_overlapping();
    }

    pub fn merge_overlapping(&mut self) {
        if self.selections.len() <= 1 {
            self.primary = 0;
            return;
        }
        let primary_head = self.selections[self.primary].head;
        self.selections
            .sort_by_key(|s| (s.range().start, s.range().end));
        let mut merged: SmallVec<[Selection; 4]> = SmallVec::new();
        for sel in self.selections.drain(..) {
            if let Some(last) = merged.last_mut() {
                let last_r = last.range();
                let sel_r = sel.range();
                if sel_r.start <= last_r.end
                    && (!sel.is_empty() && !last.is_empty() || sel_r.start == last_r.start)
                {
                    let start = last_r.start.min(sel_r.start);
                    let end = last_r.end.max(sel_r.end);
                    *last = if sel.head >= sel.anchor {
                        Selection {
                            anchor: start,
                            head: end,
                            preferred_col: sel.preferred_col,
                        }
                    } else {
                        Selection {
                            anchor: end,
                            head: start,
                            preferred_col: sel.preferred_col,
                        }
                    };
                    continue;
                }
            }
            merged.push(sel);
        }
        self.selections = merged;
        self.primary = self
            .selections
            .iter()
            .position(|s| s.head == primary_head)
            .unwrap_or(self.selections.len().saturating_sub(1));
    }

    pub fn move_left(&mut self, buffer: &TextBuffer, extend: bool) {
        for sel in &mut self.selections {
            if !extend && !sel.is_empty() {
                let start = sel.range().start;
                *sel = Selection::caret(start);
                continue;
            }
            let next_head = prev_grapheme_byte(buffer, sel.head);
            if extend {
                sel.head = next_head;
                sel.preferred_col = None;
            } else {
                *sel = Selection::caret(next_head);
            }
        }
        self.merge_overlapping();
    }

    pub fn move_right(&mut self, buffer: &TextBuffer, extend: bool) {
        for sel in &mut self.selections {
            if !extend && !sel.is_empty() {
                let end = sel.range().end;
                *sel = Selection::caret(end);
                continue;
            }
            let next_head = next_grapheme_byte(buffer, sel.head);
            if extend {
                sel.head = next_head;
                sel.preferred_col = None;
            } else {
                *sel = Selection::caret(next_head);
            }
        }
        self.merge_overlapping();
    }

    pub fn move_word_left(&mut self, buffer: &TextBuffer, extend: bool) {
        for sel in &mut self.selections {
            let next_head = prev_word_byte(buffer, sel.head);
            if extend {
                sel.head = next_head;
                sel.preferred_col = None;
            } else {
                *sel = Selection::caret(next_head);
            }
        }
        self.merge_overlapping();
    }

    pub fn move_word_right(&mut self, buffer: &TextBuffer, extend: bool) {
        for sel in &mut self.selections {
            let next_head = next_word_byte(buffer, sel.head);
            if extend {
                sel.head = next_head;
                sel.preferred_col = None;
            } else {
                *sel = Selection::caret(next_head);
            }
        }
        self.merge_overlapping();
    }

    pub fn move_up(&mut self, buffer: &TextBuffer, extend: bool) {
        for sel in &mut self.selections {
            let (line, col) = buffer.byte_to_line_col_byte(sel.head);
            let target_col = sel.preferred_col.unwrap_or(col);
            let next_head = if line == 0 {
                0
            } else {
                buffer.line_col_byte_to_byte(line - 1, target_col)
            };
            if extend {
                sel.head = next_head;
                sel.preferred_col = Some(target_col);
            } else {
                *sel = Selection {
                    anchor: next_head,
                    head: next_head,
                    preferred_col: Some(target_col),
                };
            }
        }
        self.merge_overlapping();
    }

    pub fn move_down(&mut self, buffer: &TextBuffer, extend: bool) {
        let last_line = buffer.len_lines().saturating_sub(1);
        for sel in &mut self.selections {
            let (line, col) = buffer.byte_to_line_col_byte(sel.head);
            let target_col = sel.preferred_col.unwrap_or(col);
            let next_head = if line >= last_line {
                buffer.len_bytes()
            } else {
                buffer.line_col_byte_to_byte(line + 1, target_col)
            };
            if extend {
                sel.head = next_head;
                sel.preferred_col = Some(target_col);
            } else {
                *sel = Selection {
                    anchor: next_head,
                    head: next_head,
                    preferred_col: Some(target_col),
                };
            }
        }
        self.merge_overlapping();
    }

    pub fn move_home(&mut self, buffer: &TextBuffer, extend: bool) {
        for sel in &mut self.selections {
            let (line, _) = buffer.byte_to_line_col_byte(sel.head);
            let line_range = buffer.line_content_byte_range(line);
            let line_text = buffer.line_str(line);
            let indent = line_text
                .bytes()
                .take_while(|b| *b == b' ' || *b == b'\t')
                .count();
            let first_non_ws = line_range.start + indent;
            let next_head = if sel.head == first_non_ws {
                line_range.start
            } else {
                first_non_ws
            };
            if extend {
                sel.head = next_head;
                sel.preferred_col = None;
            } else {
                *sel = Selection::caret(next_head);
            }
        }
        self.merge_overlapping();
    }

    pub fn move_end(&mut self, buffer: &TextBuffer, extend: bool) {
        for sel in &mut self.selections {
            let (line, _) = buffer.byte_to_line_col_byte(sel.head);
            let line_end = buffer.line_content_byte_range(line).end;
            if extend {
                sel.head = line_end;
                sel.preferred_col = None;
            } else {
                *sel = Selection::caret(line_end);
            }
        }
        self.merge_overlapping();
    }

    pub fn select_all(&mut self, buffer: &TextBuffer) {
        self.set_single(Selection {
            anchor: 0,
            head: buffer.len_bytes(),
            preferred_col: None,
        });
    }

    pub fn add_cursor_above(&mut self, buffer: &TextBuffer) {
        let top = *self.selections.iter().min_by_key(|s| s.head).unwrap();
        let (line, col) = buffer.byte_to_line_col_byte(top.head);
        if line > 0 {
            let target = buffer.line_col_byte_to_byte(line - 1, col);
            self.selections.push(Selection::caret(target));
            self.merge_overlapping();
        }
    }

    pub fn add_cursor_below(&mut self, buffer: &TextBuffer) {
        let bottom = *self.selections.iter().max_by_key(|s| s.head).unwrap();
        let (line, col) = buffer.byte_to_line_col_byte(bottom.head);
        if line + 1 < buffer.len_lines() {
            let target = buffer.line_col_byte_to_byte(line + 1, col);
            self.selections.push(Selection::caret(target));
            self.merge_overlapping();
        }
    }

    pub fn select_next_occurrence(&mut self, buffer: &TextBuffer) {
        let last = self.selections[self.primary];
        let query = if last.is_empty() {
            let range = word_at_offset(buffer, last.head);
            if range.is_empty() {
                return;
            }
            self.selections[self.primary] = Selection {
                anchor: range.start,
                head: range.end,
                preferred_col: None,
            };
            return;
        } else {
            buffer.slice_bytes(last.range())
        };

        let all = buffer.find_all(&query, true);
        if all.is_empty() {
            return;
        }
        let max_end = self
            .selections
            .iter()
            .map(|s| s.range().end)
            .max()
            .unwrap_or(0);
        let next = all
            .iter()
            .find(|r| r.start >= max_end)
            .or_else(|| all.first())
            .cloned();
        if let Some(r) = next
            && !self.selections.iter().any(|s| s.range() == r)
        {
            self.selections.push(Selection {
                anchor: r.start,
                head: r.end,
                preferred_col: None,
            });
            self.primary = self.selections.len() - 1;
            self.merge_overlapping();
        }
    }

    /// Insert text at every cursor/selection, updating cursor offsets cleanly.
    pub fn insert_text(&mut self, buffer: &mut TextBuffer, text: &str) {
        let mut indexed: Vec<(usize, Selection)> =
            self.selections.iter().copied().enumerate().collect();
        indexed.sort_by_key(|(_, s)| s.range().start);

        let edits: Vec<(Range<usize>, String)> = indexed
            .iter()
            .map(|(_, s)| (s.range(), text.to_string()))
            .collect();
        buffer.apply_edits(edits);

        let mut delta: isize = 0;
        let mut new_sels = vec![Selection::caret(0); indexed.len()];
        for (orig_idx, sel) in indexed {
            let r = sel.range();
            let new_start = (r.start as isize + delta).max(0) as usize;
            let new_head = new_start + text.len();
            delta += text.len() as isize - (r.end - r.start) as isize;
            new_sels[orig_idx] = Selection::caret(new_head);
        }
        self.selections = SmallVec::from_vec(new_sels);
        self.merge_overlapping();
    }

    pub fn backspace(&mut self, buffer: &mut TextBuffer) {
        let mut indexed: Vec<(usize, Range<usize>)> = self
            .selections
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let r = if s.is_empty() {
                    let prev = prev_grapheme_byte(buffer, s.head);
                    prev..s.head
                } else {
                    s.range()
                };
                (i, r)
            })
            .collect();
        indexed.sort_by_key(|(_, r)| r.start);

        let edits: Vec<(Range<usize>, String)> = indexed
            .iter()
            .filter(|(_, r)| !r.is_empty())
            .map(|(_, r)| (r.clone(), String::new()))
            .collect();
        if edits.is_empty() {
            return;
        }
        buffer.apply_edits(edits);

        let mut delta: isize = 0;
        let mut new_sels = vec![Selection::caret(0); indexed.len()];
        for (orig_idx, r) in indexed {
            let pos = (r.start as isize + delta).max(0) as usize;
            delta -= (r.end - r.start) as isize;
            new_sels[orig_idx] = Selection::caret(pos);
        }
        self.selections = SmallVec::from_vec(new_sels);
        self.merge_overlapping();
    }

    pub fn delete(&mut self, buffer: &mut TextBuffer) {
        let mut indexed: Vec<(usize, Range<usize>)> = self
            .selections
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let r = if s.is_empty() {
                    let next = next_grapheme_byte(buffer, s.head);
                    s.head..next
                } else {
                    s.range()
                };
                (i, r)
            })
            .collect();
        indexed.sort_by_key(|(_, r)| r.start);

        let edits: Vec<(Range<usize>, String)> = indexed
            .iter()
            .filter(|(_, r)| !r.is_empty())
            .map(|(_, r)| (r.clone(), String::new()))
            .collect();
        if edits.is_empty() {
            return;
        }
        buffer.apply_edits(edits);

        let mut delta: isize = 0;
        let mut new_sels = vec![Selection::caret(0); indexed.len()];
        for (orig_idx, r) in indexed {
            let pos = (r.start as isize + delta).max(0) as usize;
            delta -= (r.end - r.start) as isize;
            new_sels[orig_idx] = Selection::caret(pos);
        }
        self.selections = SmallVec::from_vec(new_sels);
        self.merge_overlapping();
    }
}

pub fn prev_grapheme_byte(buffer: &TextBuffer, byte_idx: usize) -> usize {
    if byte_idx == 0 {
        return 0;
    }
    let clamped = buffer.clamp_to_char_boundary(byte_idx);
    let (line, _) = buffer.byte_to_line_col_byte(clamped);
    let line_range = buffer.line_content_byte_range(line);
    if clamped <= line_range.start {
        if line == 0 {
            return 0;
        }
        return buffer.line_content_byte_range(line - 1).end;
    }
    let line_text = buffer.line_str(line);
    let rel = clamped - line_range.start;
    let prev_rel = line_text[..rel]
        .grapheme_indices(true)
        .next_back()
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    line_range.start + prev_rel
}

pub fn next_grapheme_byte(buffer: &TextBuffer, byte_idx: usize) -> usize {
    let len = buffer.len_bytes();
    let clamped = buffer.clamp_to_char_boundary(byte_idx);
    if clamped >= len {
        return len;
    }
    let (line, _) = buffer.byte_to_line_col_byte(clamped);
    let line_range = buffer.line_content_byte_range(line);
    if clamped >= line_range.end {
        if line + 1 >= buffer.len_lines() {
            return len;
        }
        return buffer.line_content_byte_range(line + 1).start;
    }
    let line_text = buffer.line_str(line);
    let rel = clamped - line_range.start;
    let next_rel = line_text[rel..]
        .grapheme_indices(true)
        .nth(1)
        .map(|(idx, _)| rel + idx)
        .unwrap_or(line_text.len());
    line_range.start + next_rel
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub fn prev_word_byte(buffer: &TextBuffer, byte_idx: usize) -> usize {
    let mut pos = prev_grapheme_byte(buffer, byte_idx);
    let text = buffer.slice_bytes(0..byte_idx);
    let mut chars = text.char_indices().rev().peekable();
    while let Some(&(_, c)) = chars.peek() {
        if c.is_whitespace() {
            pos = chars.next().unwrap().0;
        } else {
            break;
        }
    }
    if let Some(&(idx, first)) = chars.peek() {
        let want_word = is_word_char(first);
        pos = idx;
        chars.next();
        for (i, c) in chars {
            if is_word_char(c) == want_word && !c.is_whitespace() {
                pos = i;
            } else {
                break;
            }
        }
    }
    pos
}

pub fn next_word_byte(buffer: &TextBuffer, byte_idx: usize) -> usize {
    let len = buffer.len_bytes();
    let clamped = buffer.clamp_to_char_boundary(byte_idx);
    if clamped >= len {
        return len;
    }
    let text = buffer.slice_bytes(clamped..len);
    let mut chars = text.char_indices().peekable();
    let mut rel_end = 0;
    while let Some(&(i, c)) = chars.peek() {
        if c.is_whitespace() {
            rel_end = i + c.len_utf8();
            chars.next();
        } else {
            break;
        }
    }
    if let Some(&(_, first)) = chars.peek() {
        let want_word = is_word_char(first);
        for (i, c) in chars {
            if is_word_char(c) == want_word && !c.is_whitespace() {
                rel_end = i + c.len_utf8();
            } else {
                break;
            }
        }
    }
    clamped + rel_end
}

pub fn word_at_offset(buffer: &TextBuffer, byte_idx: usize) -> Range<usize> {
    let clamped = buffer.clamp_to_char_boundary(byte_idx);
    let (line, col) = buffer.byte_to_line_col_byte(clamped);
    let line_range = buffer.line_content_byte_range(line);
    let text = buffer.line_str(line);
    if text.is_empty() {
        return clamped..clamped;
    }
    let start_rel = text[..col]
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_word_char(c))
        .last()
        .map(|(i, _)| i)
        .unwrap_or(col);
    let end_rel = text[col..]
        .char_indices()
        .take_while(|&(_, c)| is_word_char(c))
        .last()
        .map(|(i, c)| col + i + c.len_utf8())
        .unwrap_or(col);
    (line_range.start + start_rel)..(line_range.start + end_rel)
}
