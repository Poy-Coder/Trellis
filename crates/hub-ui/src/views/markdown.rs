//! Assistant reply Markdown renderer.
//!
//! The renderer is split into two layers:
//!
//! * [`parse_blocks`] / [`parse_inline`] turn raw Markdown into a small
//!   block/inline tree. The parser is deliberately forgiving: an unclosed code
//!   fence swallows the rest of the text as code, unclosed inline delimiters
//!   are shown literally, and malformed or half-streamed input can never
//!   panic.
//! * [`render`] / [`render_with`] paint that tree with egui: inline spans are
//!   built with `LayoutJob` + `TextFormat` (real bold via the `strong` font
//!   family, synthetic italics, inline-code chips, underlined links), while
//!   lists, tables, quotes and fenced code blocks use custom layouts tuned for
//!   the warm-paper / deep-forest theme and the assistant dock.
//!
//! Public entry point (stable, called from `views::assistant`):
//!
//! ```ignore
//! crate::views::markdown::render(ui, &message.content);
//! ```
//!
//! Call it from a vertical (top-down) `Ui`; it lays itself out to
//! `ui.available_width()` and manages its own block spacing.

use crate::theme::*;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Label, Layout, Margin, Pos2,
    Rect, RichText, Sense, Stroke, TextFormat, TextWrapMode, Ui, Vec2,
};
use eframe::egui::text::CCursor;
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::OpenUrl;
use std::time::Duration;

// -------------------------------------------------------------------------
// Public options
// -------------------------------------------------------------------------

/// Default body text size used by [`render`].
const BODY_SIZE: f32 = 12.2;
/// Font size for fenced code blocks.
const CODE_SIZE: f32 = 11.0;
/// Font size for table header / body cells.
const TABLE_SIZE: f32 = 12.0;
/// Table row line height (row height stays around 27px including padding).
const TABLE_LINE_H: f32 = 17.0;
/// Horizontal padding inside a table cell (left and right).
const CELL_PAD: f32 = 7.0;

/// Optional renderer tuning. `render` uses the defaults; `render_with` lets a
/// caller shrink or grow the body text while keeping the same proportions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MdOptions {
    /// Body font size in points; headings, code and table sizes scale from it
    /// where it makes sense, but keep the compact assistant-dock proportions.
    pub body_size: f32,
}

impl Default for MdOptions {
    fn default() -> Self {
        Self {
            body_size: BODY_SIZE,
        }
    }
}

// -------------------------------------------------------------------------
// Block layer
// -------------------------------------------------------------------------

/// A block-level Markdown element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// ATX heading (`#` .. `######`). Levels above 4 render as H4.
    Heading { level: u8, text: String },
    /// A run of text lines, soft-joined (CJK-aware) and hard-broken on
    /// trailing double spaces, a trailing backslash or `<br>`.
    Paragraph(String),
    /// A bullet / ordered list (up to two visual levels).
    List { items: Vec<ListItem> },
    /// A blockquote; inner content is recursively parsed so lists, headings
    /// and code blocks inside quotes still render properly.
    Quote(Vec<Block>),
    /// A fenced code block. `closed` is `false` while streaming (or when the
    /// model forgot the closing fence); the remaining text is kept verbatim.
    CodeBlock {
        lang: Option<String>,
        code: String,
        closed: bool,
    },
    /// A pipe table. `header` and every row have the same number of cells,
    /// matching `aligns`.
    Table {
        header: Vec<String>,
        aligns: Vec<TableAlign>,
        rows: Vec<Vec<String>>,
    },
    /// Horizontal rule (`---`, `***`, `___`).
    Rule,
}

/// One list item, carrying its visual depth and marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    /// `0` = top level, `1` = nested level.
    pub depth: u8,
    pub marker: ListMarker,
    pub text: String,
}

/// List marker: a bullet or an auto-numbered ordered item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMarker {
    Bullet,
    Ordered(u64),
}

/// Column alignment parsed from a table separator row (`:---`, `:---:`, `---:`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAlign {
    Left,
    Center,
    Right,
}

/// Parse Markdown source into blocks.
///
/// The parser never fails: malformed constructs degrade to plain paragraphs,
/// and an unterminated code fence makes the rest of the input a code block.
pub fn parse_blocks(text: &str) -> Vec<Block> {
    parse_blocks_inner(text, 0)
}

fn parse_blocks_inner(text: &str, depth: usize) -> Vec<Block> {
    // Normalise line endings once; keep everything else verbatim.
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut blocks: Vec<Block> = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if trimmed.trim().is_empty() {
            i += 1;
            continue;
        }

        // 1. Fenced code block (``` or ~~~). An unclosed fence takes the rest.
        if let Some((fence_ch, fence_len, lang)) = parse_fence_open(trimmed) {
            let mut code_lines: Vec<&str> = Vec::new();
            let mut j = i + 1;
            let mut closed = false;
            while j < lines.len() {
                if is_fence_close(lines[j].trim_start(), fence_ch, fence_len) {
                    closed = true;
                    j += 1;
                    break;
                }
                code_lines.push(lines[j]);
                j += 1;
            }
            if !closed {
                // While streaming, don't show a phantom empty line at the end
                // just because the draft currently ends with a newline.
                while code_lines.last().is_some_and(|l| l.trim().is_empty()) {
                    code_lines.pop();
                }
            }
            let code = code_lines.join("\n");
            blocks.push(Block::CodeBlock { lang, code, closed });
            i = j;
            continue;
        }

        // 2. ATX heading.
        if let Some((level, content)) = parse_heading(trimmed) {
            blocks.push(Block::Heading {
                level,
                text: content.to_string(),
            });
            i += 1;
            continue;
        }

        // 3. Horizontal rule (checked before lists so `* * *` / `---` win).
        if is_rule(trimmed) {
            blocks.push(Block::Rule);
            i += 1;
            continue;
        }

        // 4. Blockquote: strip one `>` level and recursively parse the inside.
        if trimmed.starts_with('>') {
            let mut inner_lines: Vec<String> = Vec::new();
            let mut j = i;
            while j < lines.len() {
                let t = lines[j].trim_start();
                if let Some(rest) = strip_quote_prefix(t) {
                    inner_lines.push(rest.to_string());
                    j += 1;
                } else {
                    break;
                }
            }
            let inner_text = inner_lines.join("\n");
            let inner_blocks = if depth >= 4 {
                vec![Block::Paragraph(inner_text)]
            } else {
                parse_blocks_inner(&inner_text, depth + 1)
            };
            if !inner_blocks.is_empty() {
                blocks.push(Block::Quote(inner_blocks));
            }
            i = j;
            continue;
        }

        // 5. Pipe table: header row + separator row with matching cell count.
        if is_table_start(&lines, i) {
            let header_raw = split_table_row(line);
            let (sep_aligns, _) = parse_table_separator(lines[i + 1]).unwrap_or_default();
            let mut alignments = sep_aligns;
            let mut rows: Vec<Vec<String>> = Vec::new();
            let mut j = i + 2;
            while j < lines.len() {
                let t = lines[j].trim();
                if t.is_empty() || !t.contains('|') {
                    break;
                }
                rows.push(split_table_row(lines[j]));
                j += 1;
            }
            let cols = header_raw
                .len()
                .max(rows.iter().map(Vec::len).max().unwrap_or(0))
                .max(1);
            let mut header = header_raw;
            header.resize(cols, String::new());
            alignments.resize(cols, TableAlign::Left);
            for row in &mut rows {
                row.resize(cols, String::new());
            }
            blocks.push(Block::Table {
                header,
                aligns: alignments,
                rows,
            });
            i = j;
            continue;
        }

        // 6. List (bullets and ordered items; depth 0/1; indented continuation
        //    lines are folded into the previous item).
        if parse_list_marker(line).is_some() {
            let mut items: Vec<ListItem> = Vec::new();
            let mut top_kind: Option<bool> = None; // Some(ordered) at depth 0
            let mut counters = [0u64; 2];
            let mut current: Option<usize> = None;
            let mut j = i;
            while j < lines.len() {
                let raw = lines[j];
                let t = raw.trim_start();
                if t.trim().is_empty() {
                    break;
                }
                if is_rule(t) {
                    break;
                }
                if let Some((indent, marker_raw, content)) = parse_list_marker(raw) {
                    let ordered = matches!(marker_raw, ListMarker::Ordered(_));
                    let item_depth = usize::from(indent >= 2);
                    if item_depth == 0 {
                        match top_kind {
                            None => top_kind = Some(ordered),
                            Some(kind) if kind != ordered => break,
                            _ => {}
                        }
                    }
                    let marker = match marker_raw {
                        ListMarker::Bullet => {
                            counters[item_depth] = 0;
                            ListMarker::Bullet
                        }
                        ListMarker::Ordered(explicit) => {
                            if counters[item_depth] == 0 {
                                counters[item_depth] = explicit.max(1);
                            }
                            let number = counters[item_depth];
                            counters[item_depth] += 1;
                            ListMarker::Ordered(number)
                        }
                    };
                    items.push(ListItem {
                        depth: item_depth as u8,
                        marker,
                        text: content.to_string(),
                    });
                    current = Some(items.len() - 1);
                    j += 1;
                    continue;
                }
                // Indented line without a marker: continuation of the last item.
                if let Some(index) = current {
                    if leading_ws(raw).0 >= 2 {
                        append_soft_line(&mut items[index].text, raw);
                        j += 1;
                        continue;
                    }
                }
                break;
            }
            if !items.is_empty() {
                blocks.push(Block::List { items });
            }
            i = j;
            continue;
        }

        // 7. Paragraph: collect lines until a blank line or another block.
        let mut para = String::new();
        para.push_str(line.trim_start());
        let mut j = i + 1;
        while j < lines.len() {
            let raw = lines[j];
            let t = raw.trim_start();
            if t.trim().is_empty() {
                break;
            }
            if parse_fence_open(t).is_some()
                || parse_heading(t).is_some()
                || is_rule(t)
                || t.starts_with('>')
                || parse_list_marker(raw).is_some()
                || is_table_start(&lines, j)
            {
                break;
            }
            append_soft_line(&mut para, raw);
            j += 1;
        }
        if !para.trim().is_empty() {
            blocks.push(Block::Paragraph(para));
        }
        i = j;
    }

    blocks
}

// -------------------------------------------------------------------------
// Block parser helpers
// -------------------------------------------------------------------------

/// Return `(indent in columns, byte index of first non-whitespace byte)`.
/// Tabs count as four columns for structural indentation.
fn leading_ws(line: &str) -> (usize, usize) {
    let mut indent = 0usize;
    let mut idx = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => indent += 1,
            '\t' => indent += 4,
            _ => break,
        }
        idx += ch.len_utf8();
    }
    (indent, idx)
}

fn parse_fence_open(line: &str) -> Option<(u8, usize, Option<String>)> {
    let bytes = line.as_bytes();
    let first = *bytes.first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = bytes.iter().take_while(|b| **b == first).count();
    if count < 3 {
        return None;
    }
    let info = line[count..].trim();
    if first == b'`' && info.contains('`') {
        return None;
    }
    let lang = info
        .split_whitespace()
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Some((first, count, lang))
}

fn is_fence_close(line: &str, ch: u8, len: usize) -> bool {
    let bytes = line.as_bytes();
    let count = bytes.iter().take_while(|b| **b == ch).count();
    count >= len && bytes[count..].iter().all(|b| b.is_ascii_whitespace())
}

fn parse_heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &line[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let mut content = rest.trim();
    // Optional closing sequence: `## Title ##`.
    let without = content.trim_end_matches('#');
    if without.len() < content.len() {
        if without.is_empty() || without.ends_with(' ') || without.ends_with('\t') {
            content = without.trim_end();
        }
    }
    Some((hashes as u8, content))
}

fn is_rule(line: &str) -> bool {
    let mut marker: Option<u8> = None;
    let mut count = 0usize;
    for b in line.bytes() {
        if b == b' ' || b == b'\t' {
            continue;
        }
        if b == b'-' || b == b'*' || b == b'_' {
            match marker {
                None => {
                    marker = Some(b);
                    count = 1;
                }
                Some(m) if m == b => count += 1,
                _ => return false,
            }
        } else {
            return false;
        }
    }
    count >= 3
}

fn strip_quote_prefix(trimmed: &str) -> Option<&str> {
    let rest = trimmed.strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

fn parse_list_marker(line: &str) -> Option<(usize, ListMarker, &str)> {
    let (indent, start) = leading_ws(line);
    let rest = &line[start..];
    let first = rest.chars().next()?;
    if matches!(first, '-' | '*' | '+') {
        let after = &rest[1..];
        if after.is_empty() {
            return Some((indent, ListMarker::Bullet, ""));
        }
        if after.starts_with(' ') || after.starts_with('\t') {
            return Some((indent, ListMarker::Bullet, after.trim_start()));
        }
        return None;
    }
    if first.is_ascii_digit() {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() || digits.len() > 9 {
            return None;
        }
        let after_digits = &rest[digits.len()..];
        let delim = after_digits.chars().next()?;
        if delim != '.' && delim != ')' {
            return None;
        }
        let after = &after_digits[1..];
        let number = digits.parse::<u64>().unwrap_or(1);
        if after.is_empty() || after.starts_with(' ') || after.starts_with('\t') {
            return Some((indent, ListMarker::Ordered(number), after.trim_start()));
        }
        return None;
    }
    None
}

/// Split a table row on unescaped `|`, honouring `\|` and pipes inside
/// inline-code spans. Leading/trailing pipes are optional.
fn split_table_row(line: &str) -> Vec<String> {
    let mut s = line.trim();
    if let Some(rest) = s.strip_prefix('|') {
        s = rest;
    }
    if s.ends_with('|') && !s.ends_with("\\|") {
        s = &s[..s.len() - 1];
    }
    let mut cells: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_code = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                if next == '|' {
                    chars.next();
                    cur.push('|');
                    continue;
                }
            }
            cur.push('\\');
        } else if c == '`' {
            in_code = !in_code;
            cur.push(c);
        } else if c == '|' && !in_code {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn parse_table_separator(line: &str) -> Option<(Vec<TableAlign>, usize)> {
    let t = line.trim();
    if t.is_empty() || !t.contains('-') {
        return None;
    }
    if !t
        .chars()
        .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
    {
        return None;
    }
    let cells = split_table_row(t);
    if cells.is_empty() {
        return None;
    }
    let mut aligns = Vec::with_capacity(cells.len());
    for cell in &cells {
        let c = cell.trim();
        if c.is_empty() || !c.contains('-') {
            return None;
        }
        let left = c.starts_with(':');
        let right = c.ends_with(':');
        let dashes = c.trim_matches(':');
        if dashes.is_empty() || !dashes.chars().all(|ch| ch == '-') {
            return None;
        }
        aligns.push(match (left, right) {
            (true, true) => TableAlign::Center,
            (false, true) => TableAlign::Right,
            _ => TableAlign::Left,
        });
    }
    Some((aligns, cells.len()))
}

/// Is `lines[i]` a table header row (i.e. followed by a matching separator)?
fn is_table_start(lines: &[&str], i: usize) -> bool {
    if i + 1 >= lines.len() || !lines[i].contains('|') {
        return false;
    }
    let header = split_table_row(lines[i]);
    if header.is_empty() {
        return false;
    }
    match parse_table_separator(lines[i + 1]) {
        Some((_, count)) => count == header.len(),
        None => false,
    }
}

// -------------------------------------------------------------------------
// Soft line joining (paragraphs and list-item continuations)
// -------------------------------------------------------------------------

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF
    )
}

/// Should a soft line break between `prev` and `next` become a space?
/// Chinese text is joined without introducing a spurious space between Han
/// characters; Latin words get a single space; punctuation hugs its neighbour.
fn needs_space(prev: Option<char>, next: Option<char>) -> bool {
    let (Some(prev), Some(next)) = (prev, next) else {
        return false;
    };
    if is_cjk(prev) || is_cjk(next) {
        return false;
    }
    if matches!(
        next,
        ',' | '.'
            | ';'
            | ':'
            | '!'
            | '?'
            | ')'
            | ']'
            | '}'
            | '，'
            | '。'
            | '；'
            | '：'
            | '！'
            | '？'
            | '、'
            | '）'
            | '】'
            | '》'
            | '」'
            | '』'
    ) {
        return false;
    }
    if matches!(
        prev,
        '(' | '[' | '{' | '（' | '【' | '《' | '「' | '『'
    ) {
        return false;
    }
    true
}

/// Does `s` end with an HTML break tag (`<br>`, `<br/>`, `<br />`)?
fn ends_with_break_tag(s: &str) -> bool {
    let t = s.trim_end();
    if !t.ends_with('>') {
        return false;
    }
    let Some(lt) = t.rfind('<') else {
        return false;
    };
    let inner = &t[lt + 1..t.len() - 1];
    inner
        .trim()
        .trim_end_matches('/')
        .trim()
        .eq_ignore_ascii_case("br")
}

/// Append a physical source line to an accumulating paragraph / list item.
///
/// Handles Markdown hard breaks (two trailing spaces, trailing backslash,
/// trailing `<br>`), CJK-aware soft joins and single-space soft joins.
fn append_soft_line(dst: &mut String, raw_line: &str) {
    let content = raw_line.trim_start();
    if content.trim().is_empty() {
        return;
    }
    let trimmed_len = dst.trim_end().len();
    let trailing_ws = dst.len() - trimmed_len;
    let trimmed_ends_bs = dst[..trimmed_len].ends_with('\\');
    if trimmed_ends_bs {
        // Backslash hard break: drop the backslash, keep an explicit newline.
        dst.truncate(trimmed_len - 1);
        dst.push('\n');
    } else if trailing_ws >= 2 {
        // Two trailing spaces: hard break.
        dst.truncate(trimmed_len);
        dst.push('\n');
    } else {
        dst.truncate(trimmed_len);
        let ends_br = ends_with_break_tag(dst);
        if !dst.is_empty()
            && !ends_br
            && needs_space(dst.chars().last(), content.chars().next())
        {
            dst.push(' ');
        }
    }
    dst.push_str(content);
}

// -------------------------------------------------------------------------
// Inline layer
// -------------------------------------------------------------------------

/// A parsed inline element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Bold(Vec<Inline>),
    Italic(Vec<Inline>),
    Strike(Vec<Inline>),
    Code(String),
    Link { text: Vec<Inline>, url: String },
    Break,
}

/// Parse inline Markdown. Unclosed delimiters are kept as literal text.
pub fn parse_inline(text: &str) -> Vec<Inline> {
    parse_nested(text, 0)
}

fn parse_nested(text: &str, depth: usize) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::new();
    parse_inline_into(text, depth, &mut out);
    coalesce_text(&mut out);
    out
}

fn flush_text(buf: &mut String, out: &mut Vec<Inline>) {
    if !buf.is_empty() {
        out.push(Inline::Text(std::mem::take(buf)));
    }
}

fn coalesce_text(nodes: &mut Vec<Inline>) {
    let mut merged: Vec<Inline> = Vec::with_capacity(nodes.len());
    for node in nodes.drain(..) {
        match node {
            Inline::Text(text) => {
                if text.is_empty() {
                    continue;
                }
                if let Some(Inline::Text(prev)) = merged.last_mut() {
                    prev.push_str(&text);
                } else {
                    merged.push(Inline::Text(text));
                }
            }
            other => merged.push(other),
        }
    }
    *nodes = merged;
}

fn starts_with_ws(s: &str) -> bool {
    s.chars().next().is_none_or(|c| c.is_whitespace())
}

fn is_escapable(c: char) -> bool {
    // CommonMark: any ASCII punctuation character can be backslash-escaped.
    c.is_ascii_punctuation()
}

fn parse_inline_into(s: &str, depth: usize, out: &mut Vec<Inline>) {
    if depth > 8 {
        if !s.is_empty() {
            out.push(Inline::Text(s.to_string()));
        }
        return;
    }
    let mut buf = String::new();
    let mut i = 0usize;
    while i < s.len() {
        let rest = &s[i..];
        let c = rest.chars().next().unwrap_or('\0');
        match c {
            '\\' => {
                let after = &rest[1..];
                if let Some(n) = after.chars().next() {
                    if is_escapable(n) {
                        buf.push(n);
                        i += 1 + n.len_utf8();
                    } else {
                        buf.push('\\');
                        i += 1;
                    }
                } else {
                    buf.push('\\');
                    i += 1;
                }
            }
            '`' => {
                let after = &rest[1..];
                if let Some(close) = after.find('`') {
                    let raw = &after[..close];
                    if !raw.is_empty() {
                        flush_text(&mut buf, out);
                        out.push(Inline::Code(normalize_code_span(raw)));
                        i += 1 + close + 1;
                        continue;
                    }
                }
                buf.push('`');
                i += 1;
            }
            '*' | '_' => {
                let is_star = c == '*';
                let prev = s[..i].chars().next_back();
                let open_ok = if is_star {
                    true
                } else {
                    prev.is_none_or(|p| !p.is_ascii_alphanumeric())
                };
                let triple = if is_star { "***" } else { "___" };
                let double = if is_star { "**" } else { "__" };
                let boundary = !is_star;

                // ***bold italic*** / ___bold italic___
                if open_ok && rest.starts_with(triple) && !starts_with_ws(&rest[3..]) {
                    if let Some(close) = find_closing_pair(&rest[3..], triple, boundary) {
                        if close > 0 {
                            let inner = parse_nested(&rest[3..3 + close], depth + 1);
                            if !inner.is_empty() {
                                flush_text(&mut buf, out);
                                if is_star {
                                    out.push(Inline::Bold(vec![Inline::Italic(inner)]));
                                } else {
                                    out.push(Inline::Italic(vec![Inline::Bold(inner)]));
                                }
                                i += 3 + close + 3;
                                continue;
                            }
                        }
                    }
                }

                // **bold** / __bold__
                if open_ok && rest.starts_with(double) && !starts_with_ws(&rest[2..]) {
                    if let Some(close) = find_closing_pair(&rest[2..], double, boundary) {
                        if close > 0 {
                            let inner = parse_nested(&rest[2..2 + close], depth + 1);
                            if !inner.is_empty() {
                                flush_text(&mut buf, out);
                                out.push(Inline::Bold(inner));
                                i += 2 + close + 2;
                                continue;
                            }
                        }
                    }
                    // Unclosed double delimiter (streaming): show it literally.
                    buf.push_str(double);
                    i += 2;
                    continue;
                }

                // *italic* / _italic_
                let next_ok = rest[1..]
                    .chars()
                    .next()
                    .is_some_and(|n| !n.is_whitespace());
                if open_ok && next_ok {
                    let close = if is_star {
                        find_closing_star_single(&rest[1..])
                    } else {
                        find_closing_underscore_single(&rest[1..])
                    };
                    if let Some(close) = close {
                        if close > 0 {
                            let inner = parse_nested(&rest[1..1 + close], depth + 1);
                            if !inner.is_empty() {
                                flush_text(&mut buf, out);
                                out.push(Inline::Italic(inner));
                                i += 1 + close + 1;
                                continue;
                            }
                        }
                    }
                }
                buf.push(c);
                i += c.len_utf8();
            }
            '~' => {
                if rest.starts_with("~~") && !starts_with_ws(&rest[2..]) {
                    if let Some(close) = find_closing_pair(&rest[2..], "~~", false) {
                        if close > 0 {
                            let inner = parse_nested(&rest[2..2 + close], depth + 1);
                            if !inner.is_empty() {
                                flush_text(&mut buf, out);
                                out.push(Inline::Strike(inner));
                                i += 2 + close + 2;
                                continue;
                            }
                        }
                    }
                    // Unclosed `~~` -> literal.
                    buf.push_str("~~");
                    i += 2;
                    continue;
                }
                buf.push('~');
                i += 1;
            }
            '[' => {
                if let Some(link) = try_parse_link(rest) {
                    let children = if link.label.trim().is_empty() {
                        vec![Inline::Text(link.url.clone())]
                    } else {
                        parse_nested(link.label, depth + 1)
                    };
                    flush_text(&mut buf, out);
                    out.push(Inline::Link {
                        text: children,
                        url: link.url,
                    });
                    i += link.consumed;
                    continue;
                }
                buf.push('[');
                i += 1;
            }
            '!' if rest.starts_with("![") => {
                // Images are not supported; show their alt text as ordinary
                // inline content rather than leaking `![alt](url)` syntax.
                if let Some(link) = try_parse_link(&rest[1..]) {
                    let children = parse_nested(link.label, depth + 1);
                    flush_text(&mut buf, out);
                    out.extend(children);
                    i += 1 + link.consumed;
                    continue;
                }
                buf.push('!');
                i += 1;
            }
            '<' => {
                // Only `<br>` (and `<br/>`, `<br />`) is interpreted; every
                // other tag is displayed literally (never injected).
                if let Some(rel) = rest.find('>') {
                    if rel <= 16 {
                        let inner = &rest[1..rel];
                        let tag = inner.trim().trim_end_matches('/').trim();
                        if tag.eq_ignore_ascii_case("br") {
                            flush_text(&mut buf, out);
                            out.push(Inline::Break);
                            i += rel + 1;
                            continue;
                        }
                    }
                }
                buf.push('<');
                i += 1;
            }
            '\n' => {
                flush_text(&mut buf, out);
                out.push(Inline::Break);
                i += 1;
            }
            _ => {
                buf.push(c);
                i += c.len_utf8();
            }
        }
    }
    flush_text(&mut buf, out);
}

fn normalize_code_span(raw: &str) -> String {
    let s = raw.replace('\n', " ");
    // CommonMark: strip one leading and one trailing space when both exist
    // and the content is not all spaces.
    if s.len() >= 2 && s.starts_with(' ') && s.ends_with(' ') && !s.trim().is_empty() {
        s[1..s.len() - 1].to_string()
    } else {
        s
    }
}

/// Find a closing delimiter `pat` in `s` (the text after an opening
/// delimiter). The character before the match must be non-whitespace; with
/// `ascii_word_boundary` the character after the match must not be an ASCII
/// alphanumeric (used for `_` / `__` so `snake_case` stays literal).
fn find_closing_pair(s: &str, pat: &str, ascii_word_boundary: bool) -> Option<usize> {
    let mut i = 0usize;
    let mut prev: Option<char> = None;
    while i < s.len() {
        let c = s[i..].chars().next()?;
        if c == '\\' {
            let mut j = i + 1;
            if let Some(n) = s[j..].chars().next() {
                j += n.len_utf8();
            }
            prev = s[i..j].chars().next_back();
            i = j;
            continue;
        }
        if s[i..].starts_with(pat) {
            let after = &s[i + pat.len()..];
            let next = after.chars().next();
            let prev_ok = prev.is_some_and(|p| !p.is_whitespace());
            let next_ok = !ascii_word_boundary || next.is_none_or(|n| !n.is_ascii_alphanumeric());
            if prev_ok && next_ok {
                return Some(i);
            }
        }
        prev = Some(c);
        i += c.len_utf8();
    }
    None
}

/// Find the closing single `*`, skipping over `**` pairs (so bold inside
/// italic survives) and requiring a non-whitespace character before it.
fn find_closing_star_single(s: &str) -> Option<usize> {
    let mut i = 0usize;
    let mut prev: Option<char> = None;
    while i < s.len() {
        let c = s[i..].chars().next()?;
        if c == '\\' {
            let mut j = i + 1;
            if let Some(n) = s[j..].chars().next() {
                j += n.len_utf8();
            }
            prev = s[i..j].chars().next_back();
            i = j;
            continue;
        }
        if c == '*' {
            if s[i..].starts_with("**") {
                i += 2;
                prev = Some('*');
                continue;
            }
            if prev.is_some_and(|p| !p.is_whitespace()) {
                return Some(i);
            }
        }
        prev = Some(c);
        i += c.len_utf8();
    }
    None
}

/// Find the closing single `_`, skipping `__` pairs and refusing to close in
/// the middle of an ASCII word.
fn find_closing_underscore_single(s: &str) -> Option<usize> {
    let mut i = 0usize;
    let mut prev: Option<char> = None;
    while i < s.len() {
        let c = s[i..].chars().next()?;
        if c == '\\' {
            let mut j = i + 1;
            if let Some(n) = s[j..].chars().next() {
                j += n.len_utf8();
            }
            prev = s[i..j].chars().next_back();
            i = j;
            continue;
        }
        if c == '_' {
            if s[i..].starts_with("__") {
                i += 2;
                prev = Some('_');
                continue;
            }
            let next = s[i + 1..].chars().next();
            if prev.is_some_and(|p| !p.is_whitespace())
                && next.is_none_or(|n| !n.is_ascii_alphanumeric())
            {
                return Some(i);
            }
        }
        prev = Some(c);
        i += c.len_utf8();
    }
    None
}

struct ParsedLink<'a> {
    label: &'a str,
    url: String,
    /// Number of bytes consumed from the start of the source slice.
    consumed: usize,
}

/// Try to parse `[label](url)` at the start of `s` (which must start with `[`).
/// Returns `None` for incomplete syntax so the caller can fall back to literal
/// text (important while streaming).
fn try_parse_link(s: &str) -> Option<ParsedLink<'_>> {
    if !s.starts_with('[') {
        return None;
    }
    // Matching `]` for the label (supports nested brackets, escapes).
    let mut i = 1usize;
    let mut depth = 1usize;
    let mut label_end: Option<usize> = None;
    while i < s.len() {
        let c = s[i..].chars().next()?;
        if c == '\\' {
            i += 1;
            if let Some(n) = s[i..].chars().next() {
                i += n.len_utf8();
            }
            continue;
        }
        match c {
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    label_end = Some(i);
                    break;
                }
            }
            _ => {}
        }
        i += c.len_utf8();
    }
    let label_end = label_end?;
    let label = &s[1..label_end];
    let after = &s[label_end + 1..];
    if !after.starts_with('(') {
        return None;
    }
    // Matching `)` for the destination (supports balanced parentheses).
    let mut j = 1usize;
    let mut pdepth = 1usize;
    let mut close: Option<usize> = None;
    while j < after.len() {
        let c = after[j..].chars().next()?;
        if c == '\\' {
            j += 1;
            if let Some(n) = after[j..].chars().next() {
                j += n.len_utf8();
            }
            continue;
        }
        match c {
            '(' => pdepth += 1,
            ')' => {
                pdepth = pdepth.saturating_sub(1);
                if pdepth == 0 {
                    close = Some(j);
                    break;
                }
            }
            _ => {}
        }
        j += c.len_utf8();
    }
    let close = close?;
    let raw = &after[1..close];
    let url = clean_link_url(raw)?;
    let consumed = label_end + 1 + close + 1;
    Some(ParsedLink {
        label,
        url,
        consumed,
    })
}

fn clean_link_url(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    let url_part = if t.starts_with('<') {
        let end = t.find('>')?;
        &t[1..end]
    } else {
        t.split_whitespace().next()?
    };
    let mut url = String::new();
    let mut chars = url_part.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&n) = chars.peek() {
                if matches!(n, '(' | ')' | '\\' | ' ' | '[' | ']' | '<' | '>') {
                    chars.next();
                    url.push(n);
                    continue;
                }
            }
            url.push('\\');
        } else {
            url.push(c);
        }
    }
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    let normalized = if url.starts_with("http://")
        || url.starts_with("https://")
        || url.starts_with("mailto:")
    {
        url.to_string()
    } else if url.starts_with("www.") {
        format!("https://{url}")
    } else {
        url.to_string()
    };
    Some(normalized)
}

fn is_openable_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:")
}

// -------------------------------------------------------------------------
// Inline rendering (LayoutJob)
// -------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BaseFont {
    Body,
    Display,
    Strong,
}

/// Visual parameters for one inline context (body, heading, table cell, quote).
#[derive(Clone, Copy)]
struct InlineStyle {
    size: f32,
    line_height: f32,
    color: Color32,
    strong_color: Color32,
    italic_color: Color32,
    code_color: Color32,
    code_bg: Color32,
    link_color: Color32,
    base: BaseFont,
    quoted: bool,
}

impl InlineStyle {
    fn body(size: f32) -> Self {
        let size = size.max(8.0);
        let line_height = (size * 1.48).round().max(size + 3.0);
        Self {
            size,
            line_height,
            color: TEXT,
            strong_color: INK,
            italic_color: mix(TEXT, MUTED, 0.15),
            code_color: mix(INK, TERRA, 0.25),
            code_bg: alpha(INK, 18),
            link_color: BLUE,
            base: BaseFont::Body,
            quoted: false,
        }
    }

    fn quoted(self) -> Self {
        Self {
            color: mix(self.color, MUTED, 0.5),
            strong_color: mix(self.strong_color, MUTED, 0.28),
            italic_color: mix(self.italic_color, MUTED, 0.4),
            code_color: mix(self.code_color, MUTED, 0.18),
            link_color: mix(self.link_color, MUTED, 0.12),
            quoted: true,
            ..self
        }
    }
}

fn heading_style(level: u8, quoted: bool) -> InlineStyle {
    let (size, line_height, base) = match level {
        1 => (16.5, 22.0, BaseFont::Display),
        2 => (14.4, 20.0, BaseFont::Display),
        3 => (13.0, 18.0, BaseFont::Strong),
        _ => (12.6, 17.0, BaseFont::Strong),
    };
    let style = InlineStyle {
        size,
        line_height,
        color: INK,
        strong_color: INK,
        italic_color: mix(INK, MUTED, 0.35),
        code_color: mix(INK, TERRA, 0.25),
        code_bg: alpha(INK, 18),
        link_color: BLUE,
        base,
        quoted: false,
    };
    if quoted {
        style.quoted()
    } else {
        style
    }
}

fn table_header_style(quoted: bool) -> InlineStyle {
    let style = InlineStyle {
        size: TABLE_SIZE,
        line_height: TABLE_LINE_H,
        color: INK,
        strong_color: INK,
        italic_color: mix(INK, MUTED, 0.35),
        code_color: mix(INK, TERRA, 0.25),
        code_bg: alpha(INK, 18),
        link_color: BLUE,
        base: BaseFont::Strong,
        quoted: false,
    };
    if quoted {
        style.quoted()
    } else {
        style
    }
}

fn table_cell_style(quoted: bool) -> InlineStyle {
    let style = InlineStyle {
        size: TABLE_SIZE,
        line_height: TABLE_LINE_H,
        base: BaseFont::Body,
        ..InlineStyle::body(TABLE_SIZE)
    };
    if quoted {
        style.quoted()
    } else {
        style
    }
}

#[derive(Clone, Copy, Default)]
struct InlineFlags {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
}

/// A clickable region inside a laid-out inline job, measured in `char`
/// indices into `LayoutJob::text` (matching `CCursor::index`).
#[derive(Clone, Debug)]
struct LinkSpan {
    start: usize,
    end: usize,
    url: String,
}

fn inline_format(style: &InlineStyle, flags: InlineFlags) -> TextFormat {
    let underline = if flags.link {
        Stroke::new(1.0, style.link_color)
    } else {
        Stroke::NONE
    };
    if flags.code {
        let code_size = (style.size * 0.93).max(9.0);
        let color = if flags.link {
            style.link_color
        } else {
            style.code_color
        };
        return TextFormat {
            font_id: mono(code_size),
            color,
            background: style.code_bg,
            expand_bg: 0.0,
            background_margin: Margin::symmetric(3, 1),
            background_corner_radius: CornerRadius::same(4),
            line_height: Some(style.line_height),
            italics: flags.italic,
            underline,
            strikethrough: if flags.strike {
                Stroke::new(1.0, mix(color, MUTED, 0.45))
            } else {
                Stroke::NONE
            },
            ..Default::default()
        };
    }
    let font_id = match style.base {
        BaseFont::Body => {
            if flags.bold {
                strong(style.size)
            } else {
                font(style.size)
            }
        }
        BaseFont::Display => display(style.size),
        BaseFont::Strong => strong(style.size),
    };
    let color = if flags.link {
        style.link_color
    } else if flags.bold {
        style.strong_color
    } else if flags.italic {
        style.italic_color
    } else {
        style.color
    };
    TextFormat {
        font_id,
        color,
        line_height: Some(style.line_height),
        italics: flags.italic,
        underline,
        strikethrough: if flags.strike {
            Stroke::new(1.0, mix(color, MUTED, 0.45))
        } else {
            Stroke::NONE
        },
        ..Default::default()
    }
}

fn build_inline_job(nodes: &[Inline], style: &InlineStyle) -> (LayoutJob, Vec<LinkSpan>) {
    let mut job = LayoutJob::default();
    job.wrap = TextWrapping {
        max_width: f32::INFINITY,
        ..Default::default()
    };
    job.break_on_newline = true;
    job.halign = Align::LEFT;
    job.justify = false;
    let mut links: Vec<LinkSpan> = Vec::new();
    walk_inline(nodes, style, InlineFlags::default(), &mut job, &mut links);
    (job, links)
}

fn walk_inline(
    nodes: &[Inline],
    style: &InlineStyle,
    flags: InlineFlags,
    job: &mut LayoutJob,
    links: &mut Vec<LinkSpan>,
) {
    for node in nodes {
        match node {
            Inline::Text(text) => {
                if !text.is_empty() {
                    job.append(text, 0.0, inline_format(style, flags));
                }
            }
            Inline::Code(code) => {
                let f = InlineFlags {
                    code: true,
                    ..flags
                };
                job.append(code, 0.0, inline_format(style, f));
            }
            Inline::Bold(children) => {
                let f = InlineFlags {
                    bold: true,
                    ..flags
                };
                walk_inline(children, style, f, job, links);
            }
            Inline::Italic(children) => {
                let f = InlineFlags {
                    italic: true,
                    ..flags
                };
                walk_inline(children, style, f, job, links);
            }
            Inline::Strike(children) => {
                let f = InlineFlags {
                    strike: true,
                    ..flags
                };
                walk_inline(children, style, f, job, links);
            }
            Inline::Link { text, url } => {
                let start = job.text.chars().count();
                let f = InlineFlags {
                    link: true,
                    ..flags
                };
                walk_inline(text, style, f, job, links);
                let end = job.text.chars().count();
                if end > start {
                    links.push(LinkSpan {
                        start,
                        end,
                        url: url.clone(),
                    });
                }
            }
            Inline::Break => {
                let f = InlineFlags {
                    link: false,
                    code: false,
                    ..flags
                };
                job.append("\n", 0.0, inline_format(style, f));
            }
        }
    }
}

fn measure_inline(ui: &mut Ui, nodes: &[Inline], style: &InlineStyle) -> f32 {
    let (mut job, _) = build_inline_job(nodes, style);
    if job.text.is_empty() {
        return 0.0;
    }
    job.wrap = TextWrapping {
        max_width: f32::INFINITY,
        ..Default::default()
    };
    job.halign = Align::LEFT;
    job.justify = false;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    galley.size().x
}

/// Render inline nodes as a wrapping, selectable label.
fn show_inline(ui: &mut Ui, nodes: &[Inline], style: &InlineStyle) {
    show_inline_aligned(ui, nodes, style, Align::Min);
}

/// Render inline nodes with paragraph alignment (`Align::Min` / `Center` /
/// `Max`). Used by table cells; links stay clickable in every alignment.
fn show_inline_aligned(ui: &mut Ui, nodes: &[Inline], style: &InlineStyle, align: Align) {
    let (mut job, links) = build_inline_job(nodes, style);
    if job.text.is_empty() {
        return;
    }
    let halign = match align {
        Align::Center => Align::Center,
        Align::Max => Align::RIGHT,
        _ => Align::LEFT,
    };
    if links.is_empty() {
        ui.add(
            Label::new(job)
                .wrap()
                .selectable(true)
                .halign(halign),
        );
        return;
    }
    // Pre-lay out the same job so pointer positions can be mapped to links.
    // The Label below lays out the identical job with the identical wrap width.
    let wrap_w = ui.available_width();
    job.wrap.max_width = wrap_w;
    job.halign = halign;
    let mut measure = job.clone();
    measure.wrap.max_width = wrap_w;
    measure.halign = halign;
    measure.justify = ui.layout().horizontal_justify();
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(measure));
    let response = ui.add(
        Label::new(job)
            .wrap()
            .selectable(true)
            .halign(halign),
    );
    let origin = match halign {
        Align::Center => response.rect.center_top(),
        Align::RIGHT => response.rect.right_top(),
        _ => response.rect.left_top(),
    };
    let link_at = |pointer: Pos2| -> Option<&LinkSpan> {
        let local = pointer - origin;
        if local.y < -1.0 || local.y > response.rect.height() + 2.0 {
            return None;
        }
        link_hit(&galley, &links, local).map(|index| &links[index])
    };
    let hovered = response.hover_pos().and_then(|pos| link_at(pos)).cloned();
    if let Some(link) = &hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        response.show_tooltip_text(link.url.clone());
    }
    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            if let Some(link) = link_at(pos) {
                open_markdown_link(ui, &link.url);
            }
        }
    }
}

/// Find which link span the pointer (relative to the galley origin) is on.
///
/// `Galley::cursor_from_pos` snaps to the nearest character boundary, which
/// would miss the right half of a link's last character, so we test the
/// pointer against the actual cell rect of every character in each link.
fn link_hit(galley: &egui::Galley, links: &[LinkSpan], local: Vec2) -> Option<usize> {
    for (index, span) in links.iter().enumerate() {
        for ch in span.start..span.end {
            let a = galley.pos_from_cursor(CCursor::new(ch));
            let b = galley.pos_from_cursor(CCursor::new(ch + 1));
            let same_row = (a.min.y - b.min.y).abs() < 0.5;
            let y_ok = local.y >= a.min.y - 1.0 && local.y <= a.max.y + 1.0;
            if !y_ok {
                continue;
            }
            if same_row {
                let (x0, x1) = if b.min.x >= a.min.x {
                    (a.min.x, b.min.x)
                } else {
                    (b.min.x, a.min.x)
                };
                if local.x >= x0 - 0.5 && local.x <= x1 + 0.5 {
                    return Some(index);
                }
            } else if local.x >= a.min.x - 0.5 {
                // Character at the end of a wrapped row: its cell runs to the
                // right edge of that row.
                return Some(index);
            }
        }
    }
    None
}

fn open_markdown_link(ui: &Ui, url: &str) {
    let url = url.trim();
    if is_openable_url(url) {
        ui.ctx().open_url(OpenUrl::new_tab(url.to_string()));
    }
}

// -------------------------------------------------------------------------
// Block rendering
// -------------------------------------------------------------------------

/// Render Markdown into the current `ui` with default options.
///
/// The renderer uses the available width of `ui`; call it from a vertical
/// (top-down) layout such as the assistant bubble after the message header.
/// It is safe to call every frame on partial / streaming text.
pub fn render(ui: &mut Ui, text: &str) {
    render_with(ui, text, &MdOptions::default());
}

/// Render Markdown with explicit options.
pub fn render_with(ui: &mut Ui, text: &str, opts: &MdOptions) {
    if text.trim().is_empty() {
        return;
    }
    let blocks = parse_blocks(text);
    if blocks.is_empty() {
        return;
    }
    let base = InlineStyle::body(opts.body_size);
    ui.vertical(|ui| {
        let width = ui.available_width();
        if width.is_finite() && width > 0.0 {
            ui.set_width(width);
        }
        // We manage all vertical gaps explicitly so that paragraphs,
        // headings, lists and tables keep compact, predictable rhythm.
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        render_blocks(ui, &blocks, &base);
    });
}

fn gap_before(prev: &Block, next: &Block) -> f32 {
    match prev {
        Block::Heading { level, .. } => {
            let after = if *level <= 2 { 4.0 } else { 3.0 };
            match next {
                // Headings stack tightly.
                Block::Heading { .. } => 5.0,
                // Give tables / code / rules a little air after a heading so
                // the heading does not touch the block's card/edge.
                Block::Table { .. } | Block::CodeBlock { .. } | Block::Rule => after + 4.0,
                Block::List { .. } => after + 1.0,
                _ => after,
            }
        }
        Block::Rule => 7.0,
        _ => match next {
            Block::Heading { .. } => 8.0,
            Block::Rule => 8.0,
            Block::CodeBlock { .. } => 7.0,
            Block::Table { .. } => 7.0,
            _ => 6.0,
        },
    }
}

fn render_blocks(ui: &mut Ui, blocks: &[Block], base: &InlineStyle) {
    let mut prev: Option<&Block> = None;
    for (index, block) in blocks.iter().enumerate() {
        if let Some(prev_block) = prev {
            ui.add_space(gap_before(prev_block, block));
        }
        render_block(ui, block, index, base);
        prev = Some(block);
    }
}

fn render_block(ui: &mut Ui, block: &Block, index: usize, base: &InlineStyle) {
    match block {
        Block::Heading { level, text } => {
            let level = (*level).clamp(1, 4);
            let style = heading_style(level, base.quoted);
            let inlines = parse_inline(text);
            show_inline(ui, &inlines, &style);
            if level <= 2 {
                // Subtle rule under H1/H2 to structure long answers.
                ui.add_space(3.0);
                paint_hline(ui, alpha(BORDER_STRONG, 130));
            }
        }
        Block::Paragraph(text) => {
            let inlines = parse_inline(text);
            show_inline(ui, &inlines, base);
        }
        Block::List { items } => render_list(ui, items, base),
        Block::Quote(inner) => render_quote(ui, inner, base),
        Block::CodeBlock { lang, code, closed } => {
            render_code_block(ui, index, lang.as_deref(), code, *closed);
        }
        Block::Table {
            header,
            aligns,
            rows,
        } => render_table(ui, header, aligns, rows, base),
        Block::Rule => {
            paint_hline(ui, alpha(BORDER_STRONG, 170));
        }
    }
}

fn paint_hline(ui: &mut Ui, color: Color32) {
    let width = ui.available_width().max(0.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, color);
}

// -------------------------------------------------------------------------
// Lists
// -------------------------------------------------------------------------

const LIST_MARKER_W: f32 = 20.0;
const LIST_MARKER_GAP: f32 = 2.0;
const LIST_NEST_INDENT: f32 = 16.0;

fn render_list(ui: &mut Ui, items: &[ListItem], base: &InlineStyle) {
    if items.is_empty() {
        return;
    }
    let full_w = ui.available_width().max(80.0);
    let marker_h = base.line_height.max(16.0);
    for (i, item) in items.iter().enumerate() {
        let depth = item.depth.min(1) as f32;
        let indent = depth * LIST_NEST_INDENT;
        let text_w = (full_w - indent - LIST_MARKER_W - LIST_MARKER_GAP).max(40.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if indent > 0.0 {
                ui.add_space(indent);
            }
            let (marker_rect, _) =
                ui.allocate_exact_size(Vec2::new(LIST_MARKER_W, marker_h), Sense::hover());
            paint_list_marker(ui.painter(), marker_rect, item, depth);
            ui.add_space(LIST_MARKER_GAP);
            ui.allocate_ui_with_layout(
                Vec2::new(text_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(text_w);
                    let inlines = parse_inline(&item.text);
                    show_inline(ui, &inlines, base);
                },
            );
        });
        if i + 1 < items.len() {
            ui.add_space(2.0);
        }
    }
}

fn paint_list_marker(painter: &egui::Painter, rect: Rect, item: &ListItem, depth: f32) {
    let anchor = Pos2::new(rect.right() - 1.0, rect.center().y);
    match item.marker {
        ListMarker::Bullet => {
            if depth > 0.5 {
                painter.text(anchor, Align2::RIGHT_CENTER, "•", font(9.5), MUTED);
            } else {
                painter.text(
                    anchor,
                    Align2::RIGHT_CENTER,
                    "•",
                    font(11.5),
                    mix(TERRA, MUTED, 0.3),
                );
            }
        }
        ListMarker::Ordered(number) => {
            let color = if depth > 0.5 { FAINT } else { MUTED };
            let size = if depth > 0.5 { 10.4 } else { 11.0 };
            painter.text(
                anchor,
                Align2::RIGHT_CENTER,
                format!("{number}."),
                font(size),
                color,
            );
        }
    }
}

// -------------------------------------------------------------------------
// Blockquote
// -------------------------------------------------------------------------

fn render_quote(ui: &mut Ui, blocks: &[Block], base: &InlineStyle) {
    if blocks.is_empty() {
        return;
    }
    let full_w = ui.available_width().max(80.0);
    let bar_gap = 12.0;
    let inner_w = (full_w - bar_gap).max(40.0);
    let start = ui.cursor().min;
    let quote_style = base.quoted();
    let inner = ui.allocate_ui_with_layout(
        Vec2::new(full_w, 0.0),
        Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(full_w);
            ui.add_space(2.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(bar_gap);
                ui.allocate_ui_with_layout(
                    Vec2::new(inner_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(inner_w);
                        render_blocks(ui, blocks, &quote_style);
                    },
                );
            });
            ui.add_space(2.0);
        },
    );
    let used = inner.response.rect;
    if used.bottom() > used.top() {
        let bar = Rect::from_min_max(
            Pos2::new(start.x, used.top() + 1.0),
            Pos2::new(start.x + 3.0, used.bottom() - 1.0),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), mix(TERRA, BORDER_STRONG, 0.42));
    }
}

// -------------------------------------------------------------------------
// Fenced code blocks
// -------------------------------------------------------------------------

fn render_code_block(ui: &mut Ui, index: usize, lang: Option<&str>, code: &str, closed: bool) {
    let full_w = ui.available_width().max(44.0);
    // Frame width = content + 2 * (inner_margin 10 + stroke 1).
    let inner_w = (full_w - 22.0).max(20.0);
    let code_bg = mix(SURFACE_3, BORDER_STRONG, 0.3);
    Frame::new()
        .fill(code_bg)
        .stroke(Stroke::new(1.0, alpha(BORDER_STRONG, 150)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            // Header: language label on the left, copy button on the right.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if let Some(lang) = lang.map(str::trim).filter(|l| !l.is_empty()) {
                    let label = truncate(lang, 16);
                    ui.label(RichText::new(label).font(mono(9.6)).color(FAINT));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    copy_code_button(ui, index, code);
                });
            });
            ui.add_space(3.0);
            let code_text = code.replace('\t', "    ");
            if code_text.is_empty() {
                if closed {
                    ui.label(
                        RichText::new("（空代码块）")
                            .font(font(10.6))
                            .color(FAINT),
                    );
                } else {
                    ui.add_space(2.0);
                }
            } else {
                let scroll_id = ui.make_persistent_id(("md-code-scroll", index));
                egui::ScrollArea::horizontal()
                    .id_salt(scroll_id)
                    .auto_shrink([false, true])
                    // Floating scrollbars overlay the content; keep the last
                    // code line clear of the horizontal scrollbar.
                    .content_margin(Margin {
                        left: 0,
                        right: 0,
                        top: 0,
                        bottom: 5,
                    })
                    .show(ui, |ui| {
                        let job = LayoutJob::simple(
                            code_text,
                            mono(CODE_SIZE),
                            mix(INK, TEXT, 0.45),
                            f32::INFINITY,
                        );
                        ui.add(
                            Label::new(job)
                                .wrap_mode(TextWrapMode::Extend)
                                .selectable(true)
                                .halign(Align::LEFT),
                        );
                    });
            }
        });
}

fn copy_code_button(ui: &mut Ui, index: usize, code: &str) {
    let state_id = ui.make_persistent_id(("md-copy-state", index));
    let now = ui.input(|i| i.time);
    let copied = ui
        .ctx()
        .data(|data| data.get_temp::<f64>(state_id))
        .is_some_and(|at| now - at < 1.25);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(38.0, 16.0), Sense::click());
    let hovered = response.hovered();
    let color = if copied {
        MINT_DARK
    } else if hovered {
        INK
    } else {
        MUTED
    };
    if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), alpha(INK, 8));
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        if copied { "已复制" } else { "复制" },
        font(10.0),
        color,
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if response.clicked() {
        ui.ctx().copy_text(code.to_string());
        ui.ctx().data_mut(|data| data.insert_temp(state_id, now));
    }
    if copied {
        // Repaint once the "已复制" feedback expires.
        ui.ctx().request_repaint_after(Duration::from_millis(1350));
    }
    let _ = response.on_hover_text("复制代码");
}

// -------------------------------------------------------------------------
// Tables
// -------------------------------------------------------------------------

fn render_table(
    ui: &mut Ui,
    header: &[String],
    aligns: &[TableAlign],
    rows: &[Vec<String>],
    base: &InlineStyle,
) {
    let cols = header
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    if cols == 0 {
        return;
    }
    let avail = ui.available_width();
    if avail < 8.0 {
        return;
    }
    let header_style = table_header_style(base.quoted);
    let cell_style = table_cell_style(base.quoted);

    // Natural (unwrapped) width for every column.
    let mut need = vec![0.0f32; cols];
    for (col, slot) in need.iter_mut().enumerate() {
        let mut widest = 0.0f32;
        if let Some(cell) = header.get(col) {
            let nodes = parse_inline(cell);
            widest = widest.max(measure_inline(ui, &nodes, &header_style));
        }
        for row in rows {
            if let Some(cell) = row.get(col) {
                let nodes = parse_inline(cell);
                widest = widest.max(measure_inline(ui, &nodes, &cell_style));
            }
        }
        *slot = widest.min(1400.0) + 2.0 * CELL_PAD;
    }
    let widths = compute_table_widths(&need, avail);

    let total_rows = rows.len() + 1;
    let render_row = |ui: &mut Ui, row: &[String], row_index: usize| {
        let is_header = row_index == 0;
        let fill = if is_header {
            alpha(INK, 8)
        } else if row_index % 2 == 0 {
            alpha(INK, 4)
        } else {
            Color32::TRANSPARENT
        };
        let row_style = if is_header {
            &header_style
        } else {
            &cell_style
        };
        Frame::new()
            .fill(fill)
            .inner_margin(Margin::symmetric(0, 5))
            .show(ui, |ui| {
                ui.set_width(avail);
                ui.set_min_height(TABLE_LINE_H);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (col, width) in widths.iter().enumerate() {
                        let text_w = (*width - 2.0 * CELL_PAD).max(8.0);
                        let align = match aligns.get(col).copied().unwrap_or(TableAlign::Left) {
                            TableAlign::Left => Align::Min,
                            TableAlign::Center => Align::Center,
                            TableAlign::Right => Align::Max,
                        };
                        ui.add_space(CELL_PAD);
                        ui.allocate_ui_with_layout(
                            Vec2::new(text_w, 0.0),
                            Layout::top_down(align),
                            |ui| {
                                ui.set_width(text_w);
                                let cell = row.get(col).map(String::as_str).unwrap_or("");
                                if !cell.is_empty() {
                                    let nodes = parse_inline(cell);
                                    show_inline_aligned(ui, &nodes, row_style, align);
                                }
                            },
                        );
                        ui.add_space(CELL_PAD);
                    }
                });
            });
        if is_header {
            paint_hline(ui, alpha(BORDER_STRONG, 150));
        } else if row_index + 1 == total_rows {
            paint_hline(ui, alpha(BORDER_STRONG, 110));
        }
    };

    render_row(ui, header, 0);
    for (i, row) in rows.iter().enumerate() {
        render_row(ui, row, i + 1);
    }
}

/// Distribute the available width over table columns.
///
/// * If every column fits at its natural width, the spare space is handed out
///   proportionally so the table spans the full content width.
/// * Otherwise columns shrink proportionally to their natural width, but never
///   below `min_w`, so narrow cells stay readable and long cells wrap.
fn compute_table_widths(need: &[f32], avail: f32) -> Vec<f32> {
    let cols = need.len();
    if cols == 0 {
        return Vec::new();
    }
    let avail = avail.max(8.0);
    let weights: Vec<f32> = need.iter().map(|w| w.max(1.0)).collect();
    let total_need: f32 = weights.iter().sum();
    let min_w = (avail / cols as f32).min(56.0).max(4.0);
    if total_need <= avail {
        let extra = avail - total_need;
        return weights
            .iter()
            .map(|w| *w + extra * (*w / total_need))
            .collect();
    }
    let mut widths = vec![0.0f32; cols];
    let mut fixed = vec![false; cols];
    let mut remaining = avail;
    let mut free = cols;
    loop {
        let total: f32 = (0..cols)
            .filter(|&c| !fixed[c])
            .map(|c| weights[c])
            .sum();
        let mut clamped = false;
        for c in 0..cols {
            if fixed[c] {
                continue;
            }
            let share = if total > 0.0 {
                remaining * weights[c] / total
            } else {
                remaining / free.max(1) as f32
            };
            if share < min_w && free > 1 {
                widths[c] = min_w;
                fixed[c] = true;
                remaining -= min_w;
                free -= 1;
                clamped = true;
                break;
            }
        }
        if !clamped {
            for c in 0..cols {
                if !fixed[c] {
                    widths[c] = if total > 0.0 {
                        remaining * weights[c] / total
                    } else {
                        remaining / free.max(1) as f32
                    };
                }
            }
            break;
        }
    }
    widths
}

// -------------------------------------------------------------------------
// Tests
// -------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Inline {
        Inline::Text(s.to_string())
    }

    // ----- block parsing -------------------------------------------------

    #[test]
    fn parses_headings_h1_to_h4() {
        let blocks = parse_blocks("# 一级\n\n## 二级 ##\n\n### 三级\n\n#### 四级\n\n##### 五级");
        assert_eq!(
            blocks,
            vec![
                Block::Heading {
                    level: 1,
                    text: "一级".into()
                },
                Block::Heading {
                    level: 2,
                    text: "二级".into()
                },
                Block::Heading {
                    level: 3,
                    text: "三级".into()
                },
                Block::Heading {
                    level: 4,
                    text: "四级".into()
                },
                Block::Heading {
                    level: 5,
                    text: "五级".into()
                },
            ]
        );
    }

    #[test]
    fn heading_needs_space_and_keeps_trailing_hash_without_space() {
        assert_eq!(
            parse_blocks("#没有空格\n\n# C#"),
            vec![
                Block::Paragraph("#没有空格".into()),
                Block::Heading {
                    level: 1,
                    text: "C#".into()
                },
            ]
        );
    }

    #[test]
    fn parses_nested_unordered_and_ordered_lists() {
        let src = "- 第一项\n  - 子项 A\n  - 子项 B\n- 第二项\n  1. 有序子项\n  2. 第二个";
        let blocks = parse_blocks(src);
        assert_eq!(blocks.len(), 1);
        let Block::List { items } = &blocks[0] else {
            panic!("expected list, got {blocks:?}");
        };
        let expected = vec![
            (0, ListMarker::Bullet, "第一项"),
            (1, ListMarker::Bullet, "子项 A"),
            (1, ListMarker::Bullet, "子项 B"),
            (0, ListMarker::Bullet, "第二项"),
            (1, ListMarker::Ordered(1), "有序子项"),
            (1, ListMarker::Ordered(2), "第二个"),
        ];
        assert_eq!(items.len(), expected.len());
        for (item, (depth, marker, body)) in items.iter().zip(expected) {
            assert_eq!(item.depth, depth, "item {item:?}");
            assert_eq!(item.marker, marker, "item {item:?}");
            assert_eq!(item.text, body, "item {item:?}");
        }
    }

    #[test]
    fn ordered_lists_auto_number_and_split_from_bullets() {
        let blocks = parse_blocks("1. 一\n1. 二\n1. 三\n\n- 甲\n- 乙");
        assert_eq!(blocks.len(), 2);
        let Block::List { items } = &blocks[0] else {
            panic!("expected ordered list");
        };
        let numbers: Vec<ListMarker> = items.iter().map(|item| item.marker).collect();
        assert_eq!(
            numbers,
            vec![
                ListMarker::Ordered(1),
                ListMarker::Ordered(2),
                ListMarker::Ordered(3)
            ]
        );
        let Block::List { items } = &blocks[1] else {
            panic!("expected bullet list");
        };
        assert!(items.iter().all(|item| item.marker == ListMarker::Bullet));
    }

    #[test]
    fn list_continuation_lines_join_and_cjk_has_no_extra_space() {
        let blocks = parse_blocks("- first line\n  continued here\n- 第二项\n  续行内容");
        let Block::List { items } = &blocks[0] else {
            panic!("expected list");
        };
        assert_eq!(items[0].text, "first line continued here");
        assert_eq!(items[1].text, "第二项续行内容");
    }

    #[test]
    fn parses_table_with_alignment_and_ragged_rows() {
        let src = "| 任务 | 状态 | 负责人 |\n| --- | :---: | ---: |\n| **修复** | `doing` | 小王 |\n| 测试 | 待办 |";
        let blocks = parse_blocks(src);
        assert_eq!(blocks.len(), 1);
        let Block::Table {
            header,
            aligns,
            rows,
        } = &blocks[0]
        else {
            panic!("expected table, got {blocks:?}");
        };
        assert_eq!(header, &vec!["任务".to_string(), "状态".into(), "负责人".into()]);
        assert_eq!(
            aligns,
            &vec![TableAlign::Left, TableAlign::Center, TableAlign::Right]
        );
        assert_eq!(
            rows,
            &vec![
                vec!["**修复**".to_string(), "`doing`".into(), "小王".into()],
                vec!["测试".to_string(), "待办".into(), "".into()],
            ]
        );
    }

    #[test]
    fn table_cell_with_escaped_pipe_and_code_pipe() {
        let src = "| a | b |\n| --- | --- |\n| x \\| y | `p|q` |";
        let blocks = parse_blocks(src);
        let Block::Table { rows, .. } = &blocks[0] else {
            panic!("expected table");
        };
        assert_eq!(rows[0], vec!["x | y".to_string(), "`p|q`".to_string()]);
    }

    #[test]
    fn rule_lines_become_rules_not_lists_or_paragraphs() {
        let blocks = parse_blocks("段落一\n\n---\n\n***\n\n___\n\n- 列表项");
        assert_eq!(
            blocks,
            vec![
                Block::Paragraph("段落一".into()),
                Block::Rule,
                Block::Rule,
                Block::Rule,
                Block::List {
                    items: vec![ListItem {
                        depth: 0,
                        marker: ListMarker::Bullet,
                        text: "列表项".into()
                    }]
                },
            ]
        );
    }

    #[test]
    fn unclosed_code_fence_swallows_the_rest() {
        let src = "说明\n\n```rust\nfn main() {\n    let x = 1;\n";
        let blocks = parse_blocks(src);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0], Block::Paragraph("说明".into()));
        assert_eq!(
            blocks[1],
            Block::CodeBlock {
                lang: Some("rust".into()),
                code: "fn main() {\n    let x = 1;".into(),
                closed: false,
            }
        );
    }

    #[test]
    fn closed_code_fence_keeps_language_and_indentation() {
        let src = "```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n后面";
        let blocks = parse_blocks(src);
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            blocks[0],
            Block::CodeBlock {
                lang: Some("rust".into()),
                code: "fn main() {\n    println!(\"hi\");\n}".into(),
                closed: true,
            }
        );
        assert_eq!(blocks[1], Block::Paragraph("后面".into()));
    }

    #[test]
    fn empty_heading_and_bare_fence_do_not_panic() {
        let blocks = parse_blocks("#\n\n```\n");
        assert_eq!(
            blocks,
            vec![
                Block::Heading {
                    level: 1,
                    text: "".into()
                },
                Block::CodeBlock {
                    lang: None,
                    code: "".into(),
                    closed: false
                },
            ]
        );
    }

    #[test]
    fn parses_blockquote_including_nested_blocks() {
        let src = "> 引用第一段\n> 引用第二段\n\n> ## 引用标题\n> - 项一\n> - 项二";
        let blocks = parse_blocks(src);
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            blocks[0],
            Block::Quote(vec![Block::Paragraph(
                "引用第一段引用第二段".into()
            )])
        );
        assert_eq!(
            blocks[1],
            Block::Quote(vec![
                Block::Heading {
                    level: 2,
                    text: "引用标题".into()
                },
                Block::List {
                    items: vec![
                        ListItem {
                            depth: 0,
                            marker: ListMarker::Bullet,
                            text: "项一".into()
                        },
                        ListItem {
                            depth: 0,
                            marker: ListMarker::Bullet,
                            text: "项二".into()
                        },
                    ]
                },
            ])
        );
    }

    #[test]
    fn paragraph_soft_and_hard_line_breaks() {
        assert_eq!(
            parse_blocks("hello\nworld"),
            vec![Block::Paragraph("hello world".into())]
        );
        assert_eq!(
            parse_blocks("第一行\n第二行"),
            vec![Block::Paragraph("第一行第二行".into())]
        );
        assert_eq!(
            parse_blocks("line one  \nline two"),
            vec![Block::Paragraph("line one\nline two".into())]
        );
        assert_eq!(
            parse_blocks("line one<br>\nline two"),
            vec![Block::Paragraph("line one<br>line two".into())]
        );
    }

    // ----- inline parsing ------------------------------------------------

    #[test]
    fn parses_bold_and_inline_code_mixed() {
        let nodes = parse_inline("这是**粗体 `code` 混排**和 `行内` 文本");
        assert_eq!(
            nodes,
            vec![
                text("这是"),
                Inline::Bold(vec![
                    text("粗体 "),
                    Inline::Code("code".into()),
                    text(" 混排"),
                ]),
                text("和 "),
                Inline::Code("行内".into()),
                text(" 文本"),
            ]
        );
    }

    #[test]
    fn parses_italic_underscore_and_strike() {
        assert_eq!(
            parse_inline("*斜体* 与 _斜体_ 与 ~~删除~~"),
            vec![
                Inline::Italic(vec![text("斜体")]),
                text(" 与 "),
                Inline::Italic(vec![text("斜体")]),
                text(" 与 "),
                Inline::Strike(vec![text("删除")]),
            ]
        );
        // snake_case identifiers must stay literal.
        assert_eq!(
            parse_inline("driver_agent 和 allow_writes"),
            vec![text("driver_agent 和 allow_writes")]
        );
        // bold-italic triple delimiter
        assert_eq!(
            parse_inline("***同时***"),
            vec![Inline::Bold(vec![Inline::Italic(vec![text("同时")])])]
        );
        // bold inside italic
        assert_eq!(
            parse_inline("*a **b** c*"),
            vec![Inline::Italic(vec![
                text("a "),
                Inline::Bold(vec![text("b")]),
                text(" c"),
            ])]
        );
    }

    #[test]
    fn parses_links_and_keeps_label_formatting() {
        let nodes = parse_inline("见 [Trellis 文档](https://example.com/a?b=1) 和 [**粗体**](https://e.com)");
        assert_eq!(
            nodes,
            vec![
                text("见 "),
                Inline::Link {
                    text: vec![text("Trellis 文档")],
                    url: "https://example.com/a?b=1".into(),
                },
                text(" 和 "),
                Inline::Link {
                    text: vec![Inline::Bold(vec![text("粗体")])],
                    url: "https://e.com".into(),
                },
            ]
        );
    }

    #[test]
    fn link_urls_support_parentheses_titles_and_www() {
        let nodes = parse_inline(
            "[wiki](https://en.wikipedia.org/wiki/Rust_(programming_language)) [t](https://e.com \"title\") [w](www.example.com)",
        );
        let links: Vec<&str> = nodes
            .iter()
            .filter_map(|node| match node {
                Inline::Link { url, .. } => Some(url.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            links,
            vec![
                "https://en.wikipedia.org/wiki/Rust_(programming_language)",
                "https://e.com",
                "https://www.example.com",
            ]
        );
    }

    #[test]
    fn link_click_regions_cover_only_the_label_text() {
        let style = InlineStyle::body(12.2);
        let nodes = parse_inline("看 [文档](https://example.com) 吧");
        let (job, links) = build_inline_job(&nodes, &style);
        assert_eq!(links.len(), 1);
        let chars: Vec<char> = job.text.chars().collect();
        let label: String = chars[links[0].start..links[0].end].iter().collect();
        assert_eq!(label, "文档");
        assert_eq!(links[0].url, "https://example.com");
        assert_eq!(job.text, "看 文档 吧");
    }

    #[test]
    fn heading_has_no_link_links_when_plain() {
        let style = InlineStyle::body(12.2);
        let (job, links) = build_inline_job(&parse_inline("纯文本 **粗体**"), &style);
        assert!(links.is_empty());
        assert_eq!(job.text, "纯文本 粗体");
        assert!(job.sections.len() >= 2, "bold should be its own section");
        let bold = job
            .sections
            .iter()
            .find(|section| {
                &job.text[section.byte_range.start.0..section.byte_range.end.0] == "粗体"
            })
            .expect("bold section");
        assert_eq!(bold.format.font_id, strong(12.2));
        assert!(bold.format.italics == false);
    }

    #[test]
    fn escapes_produce_literal_text() {
        let nodes = parse_inline(r"转义 \*星号\* 和 \`反引号\` 以及 \[链接\](https://e.com) 和 \\");
        assert_eq!(
            nodes,
            vec![text(
                "转义 *星号* 和 `反引号` 以及 [链接](https://e.com) 和 \\"
            )]
        );
    }

    #[test]
    fn br_is_a_break_and_other_html_is_literal() {
        assert_eq!(
            parse_inline("第一行<br>第二行<BR/>第三行<br />第四行"),
            vec![
                text("第一行"),
                Inline::Break,
                text("第二行"),
                Inline::Break,
                text("第三行"),
                Inline::Break,
                text("第四行"),
            ]
        );
        assert_eq!(
            parse_inline("<div class=\"x\">hi</div> <script>alert(1)</script>"),
            vec![text(
                "<div class=\"x\">hi</div> <script>alert(1)</script>"
            )]
        );
    }

    #[test]
    fn streaming_partial_inline_syntax_is_literal_and_lossless() {
        // Unclosed bold / italic / code / strike / link all stay literal.
        assert_eq!(parse_inline("**粗"), vec![text("**粗")]);
        assert_eq!(parse_inline("**粗体*"), vec![text("**粗体*")]);
        assert_eq!(parse_inline("*斜体"), vec![text("*斜体")]);
        assert_eq!(parse_inline("`未闭合"), vec![text("`未闭合")]);
        assert_eq!(parse_inline("~~删除"), vec![text("~~删除")]);
        assert_eq!(
            parse_inline("[未闭合](https://example.com"),
            vec![text("[未闭合](https://example.com")]
        );
        assert_eq!(parse_inline("[只有标签]"), vec![text("[只有标签]")]);
        assert_eq!(parse_inline("**"), vec![text("**")]);
        assert_eq!(parse_inline("*"), vec![text("*")]);
        assert_eq!(parse_inline("`"), vec![text("`")]);
        // A complete emphasis pair after an unclosed one still parses.
        assert_eq!(
            parse_inline("**未闭合 和 *斜体*"),
            vec![text("**未闭合 和 "), Inline::Italic(vec![text("斜体")])]
        );
        // Every input character must be preserved (nothing swallowed).
        for sample in [
            "**粗",
            "~~删",
            "`code",
            "*x",
            "[a](http://e",
            "***x",
            "**a *b",
            "![[[" ,
        ] {
            let rendered: String = parse_inline(sample)
                .iter()
                .map(inline_plain_text)
                .collect();
            assert_eq!(rendered, sample, "input {sample:?} must not lose characters");
        }
    }

    fn inline_plain_text(node: &Inline) -> String {
        match node {
            Inline::Text(t) => t.clone(),
            Inline::Code(t) => t.clone(),
            Inline::Bold(children)
            | Inline::Italic(children)
            | Inline::Strike(children) => children.iter().map(inline_plain_text).collect(),
            Inline::Link { text, .. } => text.iter().map(inline_plain_text).collect(),
            Inline::Break => "\n".to_string(),
        }
    }

    // ----- render smoke tests (headless egui) ----------------------------

    fn render_at_width(width: f32, sample: &str) -> f32 {
        let ctx = egui::Context::default();
        crate::theme::setup(&ctx);
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(1400.0, 1600.0),
        ));
        let mut used_width = 0.0f32;
        let output = ctx.run_ui(raw, |ui| {
            let inner = ui.allocate_ui_with_layout(
                Vec2::new(width, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(width);
                    render(ui, sample);
                },
            );
            used_width = inner.response.rect.width();
        });
        // We are not a real renderer, so release the font-texture delta that
        // egui hands to the backend without applying it.
        output.drop_without_applying_deltas();
        used_width
    }

    const SAMPLE: &str = r##"# 总览

这是 **粗体**、*斜体*、`行内代码` 与 [链接](https://example.com) 的混排。第二行
继续写，含 <br> 强制换行与 ~~删除线~~。

## 任务列表

- 第一项 **加粗**
  - 子项 `code`
- 第二项
  续行内容对齐

1. 有序一
2. 有序二

> 引用里的 **粗体** 和 `code`
> 第二行

| 任务 | 状态 | 说明 |
| --- | :---: | ---: |
| **修复渲染** | `doing` | 这是一段比较长的中文说明，用来测试单元格在窄宽度下自动换行而不溢出表格边界 |
| 写测试 | 待办 | https://example.com/very/long/path/that/should/wrap/inside/the/cell |
| 评审 | 完成 | 短 |

```rust
fn main() {
    let x = 1;
    println!("{x}");
}
```

---

### 小节

结尾段落。
"##;

    #[test]
    fn render_sample_fits_wide_and_narrow_widths() {
        for width in [900.0f32, 620.0, 420.0, 300.0] {
            let used = render_at_width(width, SAMPLE);
            assert!(
                used <= width + 1.0,
                "markdown overflowed {width}px container: used {used}px"
            );
            assert!(used >= width - 1.0, "renderer should use available width");
        }
    }

    #[test]
    fn render_partial_streaming_text_does_not_panic_or_overflow() {
        let partial = "## 标题\n\n这是 **半截粗体 和 *半截斜体 和 `半截代码 和 [半截链接](https://example.com\n\n- 列表项 `反引号\n\n| a | b |\n| --- | --- |\n| 1 | 2 |";
        for width in [900.0f32, 360.0] {
            let used = render_at_width(width, partial);
            assert!(
                used <= width + 1.0,
                "partial markdown overflowed {width}px: used {used}px"
            );
        }
        // Unterminated code fence: the rest is rendered as code, no panic.
        let unclosed = "说明\n\n```rust\nfn main() {\n    let x = 1;";
        for width in [900.0f32, 360.0] {
            let used = render_at_width(width, unclosed);
            assert!(used <= width + 1.0, "unclosed fence overflowed {width}px");
        }
    }

    #[test]
    fn render_tiny_available_width_does_not_panic() {
        for width in [160.0f32, 80.0, 20.0] {
            let sample = "| a | b | c |\n| --- | --- | --- |\n| 很长的中文内容需要换行 | x | y |\n\n- 项\n  - 子项\n\n> 引用\n\n```\ncode\n```";
            let _ = render_at_width(width, sample);
        }
    }

    fn run_events(
        width: f32,
        sample: &str,
        make_events: impl Fn(Pos2) -> Vec<Vec<egui::Event>>,
    ) -> (Pos2, Vec<egui::PlatformOutput>) {
        let ctx = egui::Context::default();
        crate::theme::setup(&ctx);
        let mut origin = Pos2::ZERO;
        let run = |events: Vec<egui::Event>, origin: &mut Pos2| -> egui::PlatformOutput {
            let mut raw = egui::RawInput::default();
            raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0)));
            raw.events = events;
            let output = ctx.run_ui(raw, |ui| {
                *origin = ui.cursor().min;
                ui.allocate_ui_with_layout(
                    Vec2::new(width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(width);
                        render(ui, sample);
                    },
                );
            });
            let platform = output.platform_output.clone();
            // No real backend here: release the font-texture delta.
            output.drop_without_applying_deltas();
            platform
        };
        let mut outputs = vec![run(Vec::new(), &mut origin)];
        for batch in make_events(origin) {
            outputs.push(run(batch, &mut origin));
        }
        (origin, outputs)
    }

    fn click_at(pos: Pos2) -> Vec<Vec<egui::Event>> {
        let button = |pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        vec![
            vec![egui::Event::PointerMoved(pos)],
            vec![button(true)],
            vec![button(false)],
            // One more frame so post-click state (e.g. the "已复制" feedback on
            // the code-copy button) is exercised as well.
            vec![],
        ]
    }

    fn open_urls(output: &egui::PlatformOutput) -> Vec<String> {
        output
            .commands
            .iter()
            .filter_map(|command| match command {
                egui::OutputCommand::OpenUrl(url) => Some(url.url.clone()),
                _ => None,
            })
            .collect()
    }

    fn copied_texts(output: &egui::PlatformOutput) -> Vec<String> {
        output
            .commands
            .iter()
            .filter_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn clicking_a_link_opens_its_url_but_clicking_plain_text_does_not() {
        let sample = "[链接](https://example.com/x) 后续文字";
        // Click the first character of the link (top-left of the paragraph).
        let (origin, outputs) = run_events(400.0, sample, |origin| {
            click_at(origin + Vec2::new(8.0, 9.0))
        });
        let _ = origin;
        let opened: Vec<String> = outputs.iter().flat_map(open_urls).collect();
        assert_eq!(opened, vec!["https://example.com/x".to_string()]);
    }

    #[test]
    fn clicking_plain_text_after_a_link_does_not_open_it() {
        let sample = "[链接](https://example.com/x) 后续文字";
        // "后续文字" starts around x=27; x=34 lands on the second CJK char.
        let (origin, outputs) = run_events(400.0, sample, |origin| {
            click_at(origin + Vec2::new(34.0, 9.0))
        });
        let _ = origin;
        let opened: Vec<String> = outputs.iter().flat_map(open_urls).collect();
        assert!(opened.is_empty(), "plain text click opened {opened:?}");
    }

    #[test]
    fn clicking_code_block_copy_button_copies_the_code() {
        let sample = "```rust\nfn main() {}\n```";
        // Copy button: top-right of the code block frame (content top-left is
        // origin + (11, 9), button is 38x16 at the right edge of a 400px block).
        let (origin, outputs) = run_events(400.0, sample, |origin| {
            click_at(origin + Vec2::new(370.0, 17.0))
        });
        let _ = origin;
        let copied: Vec<String> = outputs.iter().flat_map(copied_texts).collect();
        assert_eq!(copied, vec!["fn main() {}".to_string()]);
    }

    #[test]
    fn table_width_allocator_never_exceeds_available() {
        for avail in [900.0f32, 420.0, 300.0, 120.0] {
            for need in [
                vec![80.0, 80.0, 80.0],
                vec![600.0, 80.0, 80.0],
                vec![40.0, 1400.0, 60.0, 90.0],
                vec![60.0, 60.0, 60.0, 60.0, 60.0, 60.0],
            ] {
                let widths = compute_table_widths(&need, avail);
                let sum: f32 = widths.iter().sum();
                assert!(
                    (sum - avail).abs() <= 0.05,
                    "need {need:?} at {avail}px summed to {sum}px"
                );
                assert!(widths.iter().all(|w| *w > 0.0));
            }
        }
    }
}
