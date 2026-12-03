//! The assistant's replies as formatted text: the common subset of Markdown that Claude writes
//! in a chat (bold, italic, inline code, code blocks, bullet and numbered lists, headings,
//! links, quotes, rules), parsed by plain functions and drawn with egui's own text layout.
//! Anything else (tables, HTML) stays as the text it is. Copy always gives the original text:
//! this module only decides how a reply is shown.

use crate::theme;
use eframe::egui::{self, text::LayoutJob, FontFamily, FontId, Stroke, TextFormat};
use std::collections::HashMap;
use std::rc::Rc;

/// How a run of text is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
}

/// A run of text in one style; `link` is the address it points to, when it is a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

/// One block of a reply, top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// A heading, level 1-6.
    Heading(u8, Vec<Span>),
    /// A paragraph; its line breaks are kept.
    Text(Vec<Span>),
    /// A list item: how deep it is nested (0 = outermost), its marker ("•" or "3.") and text.
    Item { depth: u8, marker: String, text: Vec<Span> },
    /// A code block, as written.
    Code(String),
    /// A quoted paragraph (`> `).
    Quote(Vec<Span>),
    /// A horizontal rule (`---`).
    Rule,
}

// ---- Blocks ----

/// The paragraph, list item or quote being collected line by line.
enum Open {
    Text,
    Item(u8, String),
    Quote,
}

/// A reply's Markdown as blocks.
pub fn parse(text: &str) -> Vec<Block> {
    let mut out = vec![];
    let mut open: Option<(Open, String)> = None;
    // The indents of the lists we're inside, outermost first.
    let mut lists: Vec<usize> = vec![];
    // Inside a code block: its fence character, length and indent, and the lines so far.
    let mut fence: Option<(char, usize, usize, Vec<&str>)> = None;

    fn flush(open: &mut Option<(Open, String)>, out: &mut Vec<Block>) {
        if let Some((kind, text)) = open.take() {
            let spans = inline(&text);
            out.push(match kind {
                Open::Text => Block::Text(spans),
                Open::Item(depth, marker) => Block::Item { depth, marker, text: spans },
                Open::Quote => Block::Quote(spans),
            });
        }
    }

    for line in text.lines() {
        let t = line.trim_start();
        let indent: usize = line[..line.len() - t.len()].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
        if let Some((ch, n, inset, lines)) = &mut fence {
            let run = t.chars().take_while(|c| c == ch).count();
            if run >= *n && t[run..].trim().is_empty() {
                out.push(Block::Code(lines.join("\n")));
                fence = None;
            } else {
                // (A block inside a list item is indented with it: that indent isn't code.)
                let cut = line.char_indices().take_while(|(i, c)| *i < *inset && *c == ' ').count();
                lines.push(&line[cut..]);
            }
            continue;
        }
        let t = t.trim_end();
        if let Some(ch) = t.chars().next().filter(|c| *c == '`' || *c == '~') {
            let run = t.chars().take_while(|c| *c == ch).count();
            // After the fence only a language's name: a line like ```code``` is inline code,
            // and ~~~~struck~~~~ is text.
            let plain = |c: char| c.is_alphanumeric() || matches!(c, '+' | '-' | '_' | '#' | '.');
            if run >= 3 && t[run..].trim().chars().all(plain) {
                flush(&mut open, &mut out);
                fence = Some((ch, run, indent, vec![]));
                continue;
            }
        }
        if t.is_empty() {
            flush(&mut open, &mut out);
            continue;
        }
        if let Some((level, rest)) = heading(t) {
            flush(&mut open, &mut out);
            lists.clear();
            out.push(Block::Heading(level, inline(rest)));
            continue;
        }
        if is_rule(t) {
            flush(&mut open, &mut out);
            lists.clear();
            out.push(Block::Rule);
            continue;
        }
        if let Some(rest) = t.strip_prefix('>') {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            match &mut open {
                Some((Open::Quote, text)) => {
                    text.push('\n');
                    text.push_str(rest);
                }
                _ => {
                    flush(&mut open, &mut out);
                    lists.clear();
                    open = Some((Open::Quote, rest.to_string()));
                }
            }
            continue;
        }
        if let Some((marker, rest)) = list_marker(t) {
            flush(&mut open, &mut out);
            while lists.last().is_some_and(|&i| i > indent) {
                lists.pop();
            }
            if lists.last().is_none_or(|&i| i < indent) {
                lists.push(indent);
            }
            let depth = (lists.len() - 1).min(5) as u8;
            open = Some((Open::Item(depth, marker), rest.to_string()));
            continue;
        }
        // More of the paragraph, item or quote above, or a new paragraph.
        match &mut open {
            Some((_, text)) => {
                text.push('\n');
                text.push_str(t);
            }
            None => {
                lists.clear();
                open = Some((Open::Text, t.to_string()));
            }
        }
    }
    flush(&mut open, &mut out);
    // A code block still open at the end (a reply that is still arriving).
    if let Some((_, _, _, lines)) = fence {
        out.push(Block::Code(lines.join("\n")));
    }
    out
}

/// `## Title` as (2, "Title").
fn heading(t: &str) -> Option<(u8, &str)> {
    let n = t.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&n) {
        return None;
    }
    let rest = &t[n..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    // (A closing run of #s is decoration.)
    let rest = rest.trim();
    let bare = rest.trim_end_matches('#');
    let rest = if bare.is_empty() || bare.ends_with(' ') { bare.trim_end() } else { rest };
    Some((n as u8, rest))
}

/// Three or more of the same -, * or _ and nothing else.
fn is_rule(t: &str) -> bool {
    let Some(ch) = t.chars().next().filter(|c| matches!(c, '-' | '*' | '_')) else { return false };
    t.chars().all(|c| c == ch || c == ' ') && t.chars().filter(|c| *c == ch).count() >= 3
}

/// A list item's marker as shown and the text after it: `- x`, `* x`, `+ x`, `12. x`, `3) x`.
fn list_marker(t: &str) -> Option<(String, &str)> {
    let mut chars = t.chars();
    let first = chars.next()?;
    if matches!(first, '-' | '*' | '+') {
        let rest = chars.as_str();
        return rest.starts_with([' ', '\t']).then(|| ("•".to_string(), rest.trim_start()));
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if !(1..=9).contains(&digits) {
        return None;
    }
    let rest = &t[digits..];
    let rest = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')'))?;
    rest.starts_with([' ', '\t']).then(|| (format!("{}.", &t[..digits]), rest.trim_start()))
}

// ---- Text inside a block ----

/// How far ahead a closing mark is looked for (keeps a wall of stray asterisks quick).
const REACH: usize = 4000;

/// A block's text as styled runs: `**bold**`, `*italic*`, `` `code` ``, `~~struck~~`,
/// `[text](address)`, `<https://…>` and bare web addresses. Marks that don't pair up, and
/// underscores inside words (tool_names), stay as they are.
pub fn inline(text: &str) -> Vec<Span> {
    let c: Vec<char> = text.chars().collect();
    let mut out = vec![];
    walk(&c, Style::default(), None, &mut out, 0);
    out
}

fn push(out: &mut Vec<Span>, text: &str, style: Style, link: Option<&str>) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(last) if last.style == style && last.link.as_deref() == link => last.text.push_str(text),
        _ => out.push(Span { text: text.to_string(), style, link: link.map(str::to_string) }),
    }
}

fn run_of(c: &[char], i: usize) -> usize {
    c[i..].iter().take_while(|x| **x == c[i]).count()
}

/// The end of the code span whose opening run of backticks is at `i`: (first character of its
/// closing run, the run's length).
fn code_end(c: &[char], i: usize) -> Option<(usize, usize)> {
    let n = run_of(c, i);
    let mut j = i + n;
    while j < c.len() && j < i + REACH {
        if c[j] == '`' {
            let m = run_of(c, j);
            if m == n {
                return Some((j, n));
            }
            j += m;
        } else {
            j += 1;
        }
    }
    None
}

/// Where the emphasis opened by `len` of `ch` just before `from` closes: the index of its
/// closing mark.
fn find_close(c: &[char], from: usize, ch: char, len: usize) -> Option<usize> {
    let mut j = from;
    while j < c.len() && j < from + REACH {
        match c[j] {
            '\\' => j += 2,
            '`' => j = code_end(c, j).map(|(e, n)| e + n).unwrap_or(j + run_of(c, j)),
            x if x == ch => {
                let m = run_of(c, j);
                // A run of the same length closes it; a run of three closes it with its last
                // marks (***both***); other runs belong to emphasis nested inside.
                let at = if m == len {
                    Some(j)
                } else if m == 3 && len < 3 {
                    Some(j + 3 - len)
                } else {
                    None
                };
                if let Some(at) = at {
                    let after = c.get(j + m).copied();
                    let closes = j > from && !c[j - 1].is_whitespace() && (ch != '_' || !after.is_some_and(char::is_alphanumeric));
                    if closes {
                        return Some(at);
                    }
                }
                j += m;
            }
            _ => j += 1,
        }
    }
    None
}

/// `[text](address)` starting at the `[` at `i`: (text range, address, index after it).
fn link_at(c: &[char], i: usize) -> Option<((usize, usize), String, usize)> {
    let mut depth = 0;
    let mut j = i;
    let close = loop {
        match c.get(j).copied()? {
            _ if j > i + REACH => return None,
            '\\' => j += 1,
            '`' => j = code_end(c, j).map(|(e, n)| e + n - 1).unwrap_or(j),
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    break j;
                }
            }
            _ => {}
        }
        j += 1;
    };
    if c.get(close + 1) != Some(&'(') {
        return None;
    }
    let mut depth = 0;
    let mut k = close + 1;
    let end = loop {
        match c.get(k).copied()? {
            '\n' => return None,
            _ if k > close + REACH => return None,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    break k;
                }
            }
            _ => {}
        }
        k += 1;
    };
    let inside: String = c[close + 2..end].iter().collect();
    // (An address may be followed by a "title".)
    let url = inside.split_whitespace().next().unwrap_or("").trim_start_matches('<').trim_end_matches('>');
    (!url.is_empty()).then(|| ((i + 1, close), url.to_string(), end + 1))
}

/// A bare web address starting at `i`: the index after it.
fn url_at(c: &[char], i: usize) -> Option<usize> {
    let rest = &c[i..];
    let scheme = ["https://", "http://"].iter().find(|s| rest.len() > s.len() && rest.iter().zip(s.chars()).all(|(a, b)| *a == b))?.len();
    if i > 0 && c[i - 1].is_alphanumeric() {
        return None;
    }
    let mut end = i + rest.iter().take_while(|x| !x.is_whitespace() && !matches!(x, '<' | '>' | '"' | '`')).count();
    // Punctuation after an address belongs to the sentence, as does a bracket it didn't open.
    while end > i + scheme {
        let last = c[end - 1];
        let unopened = last == ')' && c[i..end].iter().filter(|x| **x == ')').count() > c[i..end].iter().filter(|x| **x == '(').count();
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | ']') || unopened {
            end -= 1;
        } else {
            break;
        }
    }
    (end > i + scheme).then_some(end)
}

fn walk(c: &[char], style: Style, link: Option<&str>, out: &mut Vec<Span>, depth: usize) {
    let text = |a: usize, b: usize| c[a..b].iter().collect::<String>();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            '\\' if c.get(i + 1).is_some_and(|x| x.is_ascii_punctuation()) => {
                push(out, &text(i + 1, i + 2), style, link);
                i += 2;
                continue;
            }
            '`' => {
                let n = run_of(c, i);
                if let Some((end, _)) = code_end(c, i) {
                    let mut code = text(i + n, end).replace('\n', " ");
                    // (`` `a` `` has a space each side to keep its backticks apart.)
                    if code.len() > 2 && code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty() {
                        code = code[1..code.len() - 1].to_string();
                    }
                    push(out, &code, Style { code: true, ..style }, link);
                    i = end + n;
                } else {
                    push(out, &text(i, i + n), style, link);
                    i += n;
                }
                continue;
            }
            '*' | '_' | '~' if depth < 16 => {
                let n = run_of(c, i);
                let before = i.checked_sub(1).map(|p| c[p]);
                let lens: &[usize] = match (ch, n) {
                    ('~', 2) => &[2],
                    ('~', _) => &[],
                    (_, 1) => &[1],
                    (_, 2) => &[2],
                    (_, 3) => &[2, 1],
                    _ => &[],
                };
                let mut done = false;
                for &len in lens {
                    // Opens only before text, and an underscore only at the start of a word.
                    let opens = c.get(i + len).is_some_and(|x| !x.is_whitespace()) && (ch != '_' || !before.is_some_and(char::is_alphanumeric));
                    let Some(close) = opens.then(|| find_close(c, i + len, ch, len)).flatten() else { continue };
                    let inner = Style {
                        bold: style.bold || (ch != '~' && len == 2),
                        italic: style.italic || (ch != '~' && len == 1),
                        strike: style.strike || ch == '~',
                        ..style
                    };
                    walk(&c[i + len..close], inner, link, out, depth + 1);
                    i = close + len;
                    done = true;
                    break;
                }
                if !done {
                    push(out, &text(i, i + n), style, link);
                    i += n;
                }
                continue;
            }
            '[' | '!' if link.is_none() && depth < 16 => {
                let at = if ch == '!' { i + 1 } else { i };
                if c.get(at) == Some(&'[') {
                    if let Some(((a, b), url, end)) = link_at(c, at) {
                        let before = out.len();
                        walk(&c[a..b], style, Some(&url), out, depth + 1);
                        // A link with no text shows its address.
                        if out.len() == before && a == b {
                            push(out, &url, style, Some(&url));
                        }
                        i = end;
                        continue;
                    }
                }
            }
            '<' if link.is_none() => {
                if let Some(end) = url_at(c, i + 1).filter(|&e| c.get(e) == Some(&'>')) {
                    let url = text(i + 1, end);
                    push(out, &url, style, Some(&url));
                    i = end + 1;
                    continue;
                }
            }
            'h' if link.is_none() => {
                if let Some(end) = url_at(c, i) {
                    let url = text(i, end);
                    push(out, &url, style, Some(&url));
                    i = end;
                    continue;
                }
            }
            _ => {}
        }
        push(out, &text(i, i + 1), style, link);
        i += 1;
    }
}

// ---- Drawing ----

/// Replies already parsed, by their text, so a long chat isn't parsed again every frame.
#[derive(Default)]
pub struct Cache {
    parsed: HashMap<u64, Rc<Vec<Block>>>,
}

impl Cache {
    pub fn blocks(&mut self, text: &str) -> Rc<Vec<Block>> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        // (A reply that is still arriving leaves a parse behind for each of its lengths.)
        if self.parsed.len() > 512 {
            self.parsed.clear();
        }
        self.parsed.entry(h.finish()).or_insert_with(|| Rc::new(parse(text))).clone()
    }
}

const BODY: f32 = 13.0;

/// The size of a heading's text.
fn heading_size(level: u8) -> f32 {
    match level {
        1 => 16.0,
        2 => 15.0,
        3 => 14.0,
        _ => BODY,
    }
}

/// A block's runs as one piece of laid-out text, and which of its characters are links.
fn job(spans: &[Span], size: f32, heading: bool, color: egui::Color32, width: f32) -> (LayoutJob, Vec<(std::ops::Range<usize>, String)>) {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let mut links = vec![];
    let mut at = 0;
    for s in spans {
        let mut f = TextFormat { color, ..Default::default() };
        f.font_id = if s.style.code {
            FontId::monospace(size - 1.0)
        } else if s.style.bold || heading {
            FontId::new(size, FontFamily::Name("semibold".into()))
        } else {
            FontId::proportional(size)
        };
        f.italics = s.style.italic;
        if s.style.code {
            f.background = theme::WELL;
        }
        if s.style.strike {
            f.strikethrough = Stroke::new(1.0, color);
        }
        if s.link.is_some() {
            f.underline = Stroke::new(1.0, color);
        }
        job.append(&s.text, 0.0, f);
        let n = s.text.chars().count();
        if let Some(url) = &s.link {
            links.push((at..at + n, url.clone()));
        }
        at += n;
    }
    (job, links)
}

/// The character of the laid-out text under a point (relative to the text's corner).
fn char_at(galley: &egui::Galley, p: egui::Vec2) -> Option<usize> {
    use egui::text::CCursor;
    let near = galley.cursor_from_pos(p).index.0;
    [near.checked_sub(1), Some(near)].into_iter().flatten().find(|&k| {
        let (a, b) = (galley.pos_from_cursor(CCursor::new(k)), galley.pos_from_cursor(CCursor::new(k + 1)));
        a.top() == b.top() && p.x >= a.left() && p.x < b.left() && p.y >= a.top() && p.y <= a.bottom()
    })
}

/// The link among `links` (character ranges) that holds character `at`.
fn link_of(links: &[(std::ops::Range<usize>, String)], at: usize) -> Option<&str> {
    links.iter().find(|(r, _)| r.contains(&at)).map(|(_, url)| url.as_str())
}

/// One block's text: selectable, wrapping at the space there is, links underlined with their
/// address shown while the pointer is on them.
fn text(ui: &mut egui::Ui, spans: &[Span], size: f32, heading: bool, color: egui::Color32) {
    let (job, links) = job(spans, size, heading, color, ui.available_width().max(40.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let r = ui.add(egui::Label::new(galley.clone()).selectable(true));
    if links.is_empty() {
        return;
    }
    let url = r.hover_pos().and_then(|p| char_at(&galley, p - r.rect.min)).and_then(|at| link_of(&links, at));
    if let Some(url) = url {
        r.on_hover_text(url);
    }
}

/// Draw a reply's blocks, top to bottom, in the space `ui` has.
pub fn show(ui: &mut egui::Ui, blocks: &[Block]) {
    let ink = ui.visuals().text_color();
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        for (i, b) in blocks.iter().enumerate() {
            // Items of one list sit close together; everything else a line apart.
            let in_list = matches!(b, Block::Item { .. }) && matches!(blocks.get(i.wrapping_sub(1)), Some(Block::Item { .. }));
            if i > 0 && !in_list {
                ui.add_space(5.0);
            }
            match b {
                Block::Heading(level, spans) => text(ui, spans, heading_size(*level), true, ink),
                Block::Text(spans) => text(ui, spans, BODY, false, ink),
                Block::Item { depth, marker, text: spans } => {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.add_space(4.0 + 14.0 * *depth as f32);
                        ui.add(egui::Label::new(egui::RichText::new(marker).color(theme::DIM)).selectable(false));
                        ui.vertical(|ui| text(ui, spans, BODY, false, ink));
                    });
                }
                Block::Code(code) => {
                    egui::Frame::new().fill(theme::WELL).corner_radius(4).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(code.trim_end()).monospace()).selectable(true));
                    });
                }
                Block::Quote(spans) => {
                    ui.horizontal_top(|ui| {
                        ui.add_space(10.0);
                        ui.vertical(|ui| text(ui, spans, BODY, false, theme::DIM));
                    });
                }
                Block::Rule => {
                    ui.separator();
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> Span {
        Span { text: text.into(), style: Style::default(), link: None }
    }
    fn bold(text: &str) -> Span {
        Span { text: text.into(), style: Style { bold: true, ..Default::default() }, link: None }
    }
    fn italic(text: &str) -> Span {
        Span { text: text.into(), style: Style { italic: true, ..Default::default() }, link: None }
    }
    fn code(text: &str) -> Span {
        Span { text: text.into(), style: Style { code: true, ..Default::default() }, link: None }
    }
    fn link(text: &str, url: &str) -> Span {
        Span { text: text.into(), style: Style::default(), link: Some(url.into()) }
    }
    /// The text a reader sees, marks gone.
    fn shown(spans: &[Span]) -> String {
        spans.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn bold_italic_and_code_inside_a_line() {
        assert_eq!(inline("plain text"), [s("plain text")]);
        assert_eq!(inline("**Where it is:** on the roof"), [bold("Where it is:"), s(" on the roof")]);
        assert_eq!(inline("__also bold__"), [bold("also bold")]);
        assert_eq!(inline("an *italic* and _another_ word"), [s("an "), italic("italic"), s(" and "), italic("another"), s(" word")]);
        assert_eq!(inline("call `add_model` first"), [s("call "), code("add_model"), s(" first")]);
        assert_eq!(inline("``a ` b``"), [code("a ` b")]);
        assert_eq!(inline("`` `x` ``"), [code("`x`")]);
        let both = Style { bold: true, italic: true, ..Default::default() };
        assert_eq!(inline("***both***"), [Span { text: "both".into(), style: both, link: None }]);
        assert_eq!(inline("**bold with *italic* inside**"), [bold("bold with "), Span { text: "italic".into(), style: both, link: None }, bold(" inside")]);
        assert_eq!(inline("*italic with **bold** inside*"), [italic("italic with "), Span { text: "bold".into(), style: both, link: None }, italic(" inside")]);
        let bold_code = Style { bold: true, code: true, ..Default::default() };
        assert_eq!(inline("**`x`**"), [Span { text: "x".into(), style: bold_code, link: None }]);
        let struck = Style { strike: true, ..Default::default() };
        assert_eq!(inline("~~old~~ new"), [Span { text: "old".into(), style: struck, link: None }, s(" new")]);
    }

    #[test]
    fn marks_that_are_not_markdown_stay_as_text() {
        // Names with underscores, sums, sizes, a lone star, an unclosed mark.
        for plain in ["add_model and set_object", "snake_case_name", "2 * 3 * 4", "9×9×20", "a * b", "**never closed", "*never closed", "`never closed", "~approx~", "a ** b ** c", "****", "_", "*", "x_", "[not a link]", "[text] (gap)", "[a](", "![", "<b>", "<not a link>"] {
            assert_eq!(inline(plain), [s(plain)], "{plain}");
        }
        // Marks inside code are code.
        assert_eq!(inline("`**not bold**`"), [code("**not bold**")]);
        assert_eq!(inline("`a_b` and `c_d`"), [code("a_b"), s(" and "), code("c_d")]);
        // A backslash keeps a mark as itself.
        assert_eq!(inline(r"\*not italic\* and \`not code\`"), [s("*not italic* and `not code`")]);
        assert_eq!(inline(r"C:\Users\tim"), [s(r"C:\Users\tim")]);
        // Emphasis doesn't close on a mark that follows a space, or run into a code span.
        assert_eq!(inline("*a `*` b*"), [italic("a "), Span { text: "*".into(), style: Style { italic: true, code: true, ..Default::default() }, link: None }, italic(" b")]);
        // Nothing is ever lost: what isn't a mark is shown.
        assert_eq!(shown(&inline("**a* b_ `c")), "**a* b_ `c");
    }

    #[test]
    fn links_keep_their_text_and_address() {
        assert_eq!(inline("see [the docs](https://example.com/a_b) now"), [s("see "), link("the docs", "https://example.com/a_b"), s(" now")]);
        assert_eq!(inline("[a (b)](https://x.org/p_(q))"), [link("a (b)", "https://x.org/p_(q)")]);
        assert_eq!(inline("[t](https://x.org \"title\")"), [link("t", "https://x.org")]);
        assert_eq!(inline("[](https://x.org)"), [link("https://x.org", "https://x.org")]);
        assert_eq!(inline("![picture](shot.png)"), [link("picture", "shot.png")]);
        // Styled link text keeps the address on every run.
        let got = inline("[**bold** link](https://x.org)");
        assert_eq!(got.len(), 2);
        assert!(got[0].style.bold && got.iter().all(|s| s.link.as_deref() == Some("https://x.org")));
        assert_eq!(shown(&got), "bold link");
        // Bare addresses, without the sentence's punctuation.
        assert_eq!(inline("at https://example.com/x_y."), [s("at "), link("https://example.com/x_y", "https://example.com/x_y"), s(".")]);
        assert_eq!(inline("(see http://a.b/c)"), [s("(see "), link("http://a.b/c", "http://a.b/c"), s(")")]);
        assert_eq!(inline("<https://a.b>"), [link("https://a.b", "https://a.b")]);
        assert_eq!(inline("https://en.wikipedia.org/wiki/Voxel_(disambiguation)"), [link("https://en.wikipedia.org/wiki/Voxel_(disambiguation)", "https://en.wikipedia.org/wiki/Voxel_(disambiguation)")]);
        assert_eq!(inline("https:// and http"), [s("https:// and http")]);
        // Hovering: which link a character belongs to.
        let (_, links) = job(&inline("go to [here](https://x.org) or [there](https://y.org)."), BODY, false, theme::INK, 300.0);
        assert_eq!(links, [(6..10, "https://x.org".to_string()), (14..19, "https://y.org".to_string())]);
        assert_eq!(link_of(&links, 5), None);
        assert_eq!(link_of(&links, 6), Some("https://x.org"));
        assert_eq!(link_of(&links, 9), Some("https://x.org"));
        assert_eq!(link_of(&links, 10), None);
        assert_eq!(link_of(&links, 18), Some("https://y.org"));
    }

    #[test]
    fn blocks_headings_lists_code_and_rules() {
        let text = "# Title\n\nDone. **Where it is:** at the centre.\nSecond line.\n\n## Changes ##\n- first `a_b`\n- second\n  continued\n  - nested\n    - deeper\n- third\n\n1. one\n2) two\n10. ten\n\n```rust\nlet x = **1**;\n\n  indented\n```\n---\n> quoted *text*\n> more\n\nlast";
        let got = parse(text);
        let item = |depth: u8, marker: &str, spans: Vec<Span>| Block::Item { depth, marker: marker.into(), text: spans };
        assert_eq!(
            got,
            [
                Block::Heading(1, vec![s("Title")]),
                Block::Text(vec![s("Done. "), bold("Where it is:"), s(" at the centre.\nSecond line.")]),
                Block::Heading(2, vec![s("Changes")]),
                item(0, "•", vec![s("first "), code("a_b")]),
                item(0, "•", vec![s("second\ncontinued")]),
                item(1, "•", vec![s("nested")]),
                item(2, "•", vec![s("deeper")]),
                item(0, "•", vec![s("third")]),
                item(0, "1.", vec![s("one")]),
                item(0, "2.", vec![s("two")]),
                item(0, "10.", vec![s("ten")]),
                Block::Code("let x = **1**;\n\n  indented".into()),
                Block::Rule,
                Block::Quote(vec![s("quoted "), italic("text"), s("\nmore")]),
                Block::Text(vec![s("last")]),
            ]
        );
    }

    #[test]
    fn block_edge_cases() {
        // Not headings, lists or rules.
        assert_eq!(parse("#hashtag"), [Block::Text(vec![s("#hashtag")])]);
        assert_eq!(parse("####### seven"), [Block::Text(vec![s("####### seven")])]);
        assert_eq!(parse("-5 is below"), [Block::Text(vec![s("-5 is below")])]);
        assert_eq!(parse("3.5 voxels"), [Block::Text(vec![s("3.5 voxels")])]);
        assert_eq!(parse("2026. A year"), [Block::Item { depth: 0, marker: "2026.".into(), text: vec![s("A year")] }]);
        assert_eq!(parse("--"), [Block::Text(vec![s("--")])]);
        assert_eq!(parse("***"), [Block::Rule]);
        assert_eq!(parse("- - -"), [Block::Rule]);
        assert_eq!(parse("**bold** start"), [Block::Text(vec![bold("bold"), s(" start")])]);
        assert_eq!(parse("*italic* start"), [Block::Text(vec![italic("italic"), s(" start")])]);
        assert_eq!(parse("* item"), [Block::Item { depth: 0, marker: "•".into(), text: vec![s("item")] }]);
        // Headings of every level; a heading with nothing after it.
        assert_eq!(parse("### Three\n###### Six\n#"), [Block::Heading(3, vec![s("Three")]), Block::Heading(6, vec![s("Six")]), Block::Heading(1, vec![])]);
        assert_eq!(parse("# C#"), [Block::Heading(1, vec![s("C#")])]);
        // Lists nested by any indent, and back out again; numbered inside bullets.
        let depths: Vec<u8> = parse("- a\n    - b\n        1. c\n    - d\n- e\n\n   - f").iter().map(|b| if let Block::Item { depth, .. } = b { *depth } else { 9 }).collect();
        assert_eq!(depths, [0, 1, 2, 1, 0, 1]);
        // A code block still open (the reply is arriving), one inside a list, a ~~~ one, and
        // a longer fence holding a shorter one.
        assert_eq!(parse("```\nhalf"), [Block::Code("half".into())]);
        assert_eq!(parse("- item\n  ```\n  code\n  ```"), [Block::Item { depth: 0, marker: "•".into(), text: vec![s("item")] }, Block::Code("code".into())]);
        assert_eq!(parse("  ```\n    deeper\n not so deep\n  ```"), [Block::Code("  deeper\nnot so deep".into())]);
        assert_eq!(parse("~~~\n# not a heading\n~~~"), [Block::Code("# not a heading".into())]);
        assert_eq!(parse("````\n```\ninner\n```\n````"), [Block::Code("```\ninner\n```".into())]);
        assert_eq!(parse("```one line```"), [Block::Text(vec![code("one line")])]);
        // Windows line ends, blank runs, nothing at all.
        assert_eq!(parse("a\r\n\r\n\r\nb\r\n"), [Block::Text(vec![s("a")]), Block::Text(vec![s("b")])]);
        assert_eq!(parse(""), []);
        assert_eq!(parse("\n\n"), []);
        // A table isn't formatted: it stays as its text.
        assert_eq!(parse("| a | b |\n|---|---|\n| 1 | 2 |"), [Block::Text(vec![s("| a | b |\n|---|---|\n| 1 | 2 |")])]);
    }

    /// Whatever arrives, parsing ends, never panics and never drops or reorders a letter or digit.
    #[test]
    fn any_text_parses_and_keeps_its_words() {
        let pieces = ["**", "*", "_", "`", "```", "~~", "[", "]", "(", ")", "<", ">", "\\", "\n", "\n\n", " ", "- ", "1. ", "# ", "> ", "https://a.b/c", "word", "é", "日本", "!", "|", "---"];
        let mut seed = 0x2545f491u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize
        };
        for _ in 0..3000 {
            let text: String = (0..next() % 14).map(|_| pieces[next() % pieces.len()]).collect();
            let blocks = parse(&text);
            let mut seen = String::new();
            for b in &blocks {
                match b {
                    Block::Heading(_, sp) | Block::Text(sp) | Block::Quote(sp) => seen += &shown(sp),
                    Block::Item { marker, text, .. } => {
                        seen += marker;
                        seen += &shown(text);
                    }
                    Block::Code(c) => seen += c,
                    Block::Rule => {}
                }
            }
            // (A link's address and a code block's language aren't shown.)
            if !text.contains("](") && !text.contains("```") && !text.contains("~~~") {
                let letters = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
                assert_eq!(letters(&seen), letters(&text), "{text:?} -> {blocks:?}");
            }
        }
        // A wall of marks is quick.
        let wall = "*_`[".repeat(20_000);
        let t = std::time::Instant::now();
        parse(&wall);
        assert!(t.elapsed().as_secs() < 5);
    }

    #[test]
    fn the_cache_parses_a_reply_once() {
        let mut c = Cache::default();
        let a = c.blocks("**a**");
        let b = c.blocks("**a**");
        assert!(Rc::ptr_eq(&a, &b));
        assert_eq!(*c.blocks("b"), [Block::Text(vec![s("b")])]);
        for i in 0..2000 {
            c.blocks(&format!("reply {i}"));
        }
        assert!(c.parsed.len() <= 513);
    }

    /// The reply is drawn with the app's fonts without a window: no panic, a sensible height,
    /// and the link under the pointer is found from the laid-out text.
    #[test]
    fn a_reply_lays_out_without_a_window() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let input = || egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 2000.0))), ..Default::default() };
        let text = "# Title\n\nDone. **Where it is:** at the *centre*, see [the docs](https://example.com) for `add_model`.\n\n- one\n  - two with a long line that has to wrap around in a narrow panel like the chat's own column\n1. three\n\n```\ncode\n```\n> quote\n\n---\n~~gone~~ https://example.com/x";
        let blocks = parse(text);
        let mut heights = vec![];
        for _ in 0..2 {
            let mut out = ctx.run_ui(input(), |ui| {
                let top = ui.cursor().top();
                show(ui, &blocks);
                show(ui, &[]);
                heights.push(ui.cursor().top() - top);
            });
            out.textures_delta.clear();
        }
        assert!(heights[1] > 150.0 && heights[1] < 900.0, "{heights:?}");
        assert_eq!(heights[0], heights[1]);
        // Each character of a link is found at its place; the text beside it isn't a link.
        let mut out = ctx.run_ui(input(), |ui| {
            let spans = inline("go to [here](https://x.org) or on");
            let (job, links) = job(&spans, BODY, false, theme::INK, 300.0);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            use egui::text::CCursor;
            let mid = |k: usize| {
                let (a, b) = (galley.pos_from_cursor(CCursor::new(k)), galley.pos_from_cursor(CCursor::new(k + 1)));
                egui::vec2((a.left() + b.left()) / 2.0, a.center().y)
            };
            for k in 0..15 {
                assert_eq!(char_at(&galley, mid(k)), Some(k), "character {k}");
            }
            assert_eq!(char_at(&galley, mid(7)).and_then(|at| link_of(&links, at)), Some("https://x.org"));
            assert_eq!(char_at(&galley, mid(3)).and_then(|at| link_of(&links, at)), None);
            assert_eq!(char_at(&galley, mid(11)).and_then(|at| link_of(&links, at)), None);
            // Off the end of the line, or below it: nothing.
            assert_eq!(char_at(&galley, egui::vec2(290.0, mid(0).y)), None);
            assert_eq!(char_at(&galley, egui::vec2(mid(7).x, 200.0)), None);
        });
        out.textures_delta.clear();
    }
}
