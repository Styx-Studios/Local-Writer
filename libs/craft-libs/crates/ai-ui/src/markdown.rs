//! The assistant's Markdown, drawn: the subset a chat answer uses.
//!
//! Headings, paragraphs, `**bold**`, `*italic*`, `~~struck~~`, `` `code` ``, fenced code blocks in
//! the monospace face, `-`/`*`/`+` and numbered lists (nested by indent), `>` quotes, rules, and
//! pipe tables as monospace text. A link shows its text and its address (the panel opens no links).
//! Anything else stays as written.
//!
//! The text is read again every frame, so a streaming answer is always drawn from what has arrived:
//! an open fence is a code block up to the end, and a `**` with no closing pair yet is plain text.
//! Each block is one label (one node for a screen reader), selectable like any label of the panel.
//! The text itself is never changed: what the app copies or inserts is the Markdown the model wrote.

/// One block of the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Block {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph(String),
    /// A list item: its nesting, its marker (`•`, `1.`) and its text.
    Item {
        depth: usize,
        marker: String,
        text: String,
    },
    Quote(String),
    /// A fenced block, the fence lines left out; an unclosed fence runs to the end.
    Code(String),
    /// Pipe table lines, as written.
    Table(String),
    Rule,
}

/// What a run of text looks like.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub strong: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    /// A link's address, shown after its text.
    pub address: bool,
}

/// The blocks of `text`.
pub(crate) fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    // The block being gathered, when it spans lines.
    let mut open: Option<Block> = None;
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if let Some(fence) = fence_of(trimmed) {
            close(&mut open, &mut out);
            let mut code = Vec::new();
            for inner in lines.by_ref() {
                let inner_trimmed = inner.trim_start();
                if inner_trimmed.starts_with(fence) && inner_trimmed.trim_end().chars().all(|c| c == fence_char(fence)) {
                    break;
                }
                code.push(strip_indent(inner, indent));
            }
            out.push(Block::Code(code.join("\n")));
            continue;
        }
        if trimmed.is_empty() {
            close(&mut open, &mut out);
            continue;
        }
        if let Some((level, heading)) = heading_of(trimmed) {
            close(&mut open, &mut out);
            out.push(Block::Heading { level, text: heading.to_string() });
            continue;
        }
        if is_rule(trimmed) {
            close(&mut open, &mut out);
            out.push(Block::Rule);
            continue;
        }
        if let Some(quoted) = trimmed.strip_prefix('>') {
            let quoted = quoted.strip_prefix(' ').unwrap_or(quoted);
            match &mut open {
                Some(Block::Quote(text)) => {
                    text.push('\n');
                    text.push_str(quoted);
                }
                _ => {
                    close(&mut open, &mut out);
                    open = Some(Block::Quote(quoted.to_string()));
                }
            }
            continue;
        }
        if let Some((marker, item)) = item_of(trimmed) {
            close(&mut open, &mut out);
            open = Some(Block::Item { depth: (indent / 2).min(4), marker, text: item.to_string() });
            continue;
        }
        if trimmed.starts_with('|') {
            match &mut open {
                Some(Block::Table(text)) => {
                    text.push('\n');
                    text.push_str(trimmed.trim_end());
                }
                _ => {
                    close(&mut open, &mut out);
                    open = Some(Block::Table(trimmed.trim_end().to_string()));
                }
            }
            continue;
        }
        // A line of text: it carries on the item, quote or paragraph before it.
        match &mut open {
            Some(Block::Paragraph(text) | Block::Item { text, .. } | Block::Quote(text)) => {
                text.push('\n');
                text.push_str(trimmed.trim_end());
            }
            _ => {
                close(&mut open, &mut out);
                open = Some(Block::Paragraph(trimmed.trim_end().to_string()));
            }
        }
    }
    close(&mut open, &mut out);
    out
}

fn close(open: &mut Option<Block>, out: &mut Vec<Block>) {
    if let Some(block) = open.take() {
        out.push(block);
    }
}

/// The fence that opens a code block (three or more backticks or tildes).
fn fence_of(line: &str) -> Option<&str> {
    for mark in ['`', '~'] {
        let count = line.chars().take_while(|&c| c == mark).count();
        if count >= 3 {
            return Some(&line[..count]);
        }
    }
    None
}

fn fence_char(fence: &str) -> char {
    fence.chars().next().unwrap_or('`')
}

/// `line` without up to `indent` leading spaces (the fence's own indent).
fn strip_indent(line: &str, indent: usize) -> &str {
    let spaces = line.chars().take(indent).take_while(|&c| c == ' ').count();
    &line[spaces..]
}

fn heading_of(line: &str) -> Option<(u8, &str)> {
    let level = line.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &line[level..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim_end();
    u8::try_from(level).ok().map(|level| (level, text))
}

fn is_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3 && ['-', '*', '_'].iter().any(|&mark| compact.chars().all(|c| c == mark))
}

/// A list item's marker (`•` for any bullet, the number as written for an ordered one) and text.
fn item_of(line: &str) -> Option<(String, &str)> {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            return Some(("•".to_string(), rest.trim_start()));
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let rest = &line[digits..];
        for close in [". ", ") "] {
            if let Some(text) = rest.strip_prefix(close) {
                return Some((format!("{}{}", &line[..digits], close.trim_end()), text.trim_start()));
            }
        }
    }
    None
}

/// The runs of `text` with their looks. Delimiters without a closing pair stay as text.
pub(crate) fn spans(text: &str) -> Vec<(String, Style)> {
    let mut out = Vec::new();
    inline(&text.chars().collect::<Vec<_>>(), Style::default(), &mut out);
    out
}

fn push(out: &mut Vec<(String, Style)>, text: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some((last, last_style)) if *last_style == style => last.push_str(text),
        _ => out.push((text.to_string(), style)),
    }
}

/// Where `mark` closes after `from`: not right after an opening space, not before nothing.
fn closing(chars: &[char], from: usize, mark: &[char]) -> Option<usize> {
    let mut at = from + 1;
    while at + mark.len() <= chars.len() {
        if chars[at..at + mark.len()] == *mark && !chars[at - 1].is_whitespace() {
            // `**` that is really the start of `***`: keep looking.
            let longer = chars.get(at + mark.len()) == Some(&mark[0]);
            if !longer || mark.len() == 3 {
                return Some(at);
            }
        }
        at += 1;
    }
    None
}

fn inline(chars: &[char], style: Style, out: &mut Vec<(String, Style)>) {
    let mut text = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        // A backslash before punctuation: the punctuation itself.
        if c == '\\' && next.is_some_and(|n| n.is_ascii_punctuation()) {
            text.extend(next);
            i += 2;
            continue;
        }
        if c == '`' {
            let run = chars[i..].iter().take_while(|&&c| c == '`').count();
            let fence = vec!['`'; run];
            let close = (i + run..=chars.len().saturating_sub(run))
                .find(|&at| chars[at..at + run] == *fence && chars.get(at + run) != Some(&'`') && chars.get(at.wrapping_sub(1)) != Some(&'`'));
            if let Some(close) = close.filter(|&close| close > i + run) {
                push(out, &text, style);
                text.clear();
                let code: String = chars[i + run..close].iter().collect();
                let code = if code.len() > 2 && code.starts_with(' ') && code.ends_with(' ') { &code[1..code.len() - 1] } else { &code };
                push(out, code, Style { code: true, ..style });
                i = close + run;
            } else {
                text.extend(&chars[i..i + run]);
                i += run;
            }
            continue;
        }
        if c == '*' || c == '_' || c == '~' {
            let run = chars[i..].iter().take_while(|&&r| r == c).count();
            let before = i.checked_sub(1).map(|at| chars[at]);
            // `snake_case_words` are words, not emphasis.
            let intraword = c == '_' && before.is_some_and(char::is_alphanumeric);
            let opens = next.is_some_and(|n| !n.is_whitespace()) && !intraword;
            let take = match (c, run) {
                ('~', 2..) => 2,
                ('~', _) => 0,
                (_, 3..) => 3,
                (_, n) => n,
            };
            if opens && take > 0 {
                let mark = vec![c; take];
                if let Some(close) = closing(chars, i + take - 1, &mark).filter(|&close| close > i + take) {
                    let after = chars.get(close + take).copied();
                    if !(c == '_' && after.is_some_and(char::is_alphanumeric)) {
                        push(out, &text, style);
                        text.clear();
                        let inner = match (c, take) {
                            ('~', _) => Style { strike: true, ..style },
                            (_, 1) => Style { italic: true, ..style },
                            (_, 2) => Style { strong: true, ..style },
                            _ => Style { strong: true, italic: true, ..style },
                        };
                        inline(&chars[i + take..close], inner, out);
                        i = close + take;
                        continue;
                    }
                }
            }
            text.extend(&chars[i..i + run]);
            i += run;
            continue;
        }
        if c == '['
            && let Some((label_end, address, end)) = link(chars, i)
        {
            push(out, &text, style);
            text.clear();
            let label: String = chars[i + 1..label_end].iter().collect();
            inline(&chars[i + 1..label_end], style, out);
            if address != label && !address.is_empty() {
                push(out, &format!(" ({address})"), Style { address: true, ..style });
            }
            i = end;
            continue;
        }
        if c == '<'
            && let Some(end) = chars[i..].iter().position(|&c| c == '>')
        {
            let inside: String = chars[i + 1..i + end].iter().collect();
            if inside.starts_with("http://") || inside.starts_with("https://") || inside.starts_with("mailto:") {
                push(out, &text, style);
                text.clear();
                push(out, &inside, style);
                i += end + 1;
                continue;
            }
        }
        text.push(c);
        i += 1;
    }
    push(out, &text, style);
}

/// `[label](address)` at `start`: where the label ends, the address, and where the link ends.
fn link(chars: &[char], start: usize) -> Option<(usize, String, usize)> {
    let mut depth = 0usize;
    let mut label_end = None;
    for (at, &c) in chars.iter().enumerate().skip(start) {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    label_end = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let label_end = label_end?;
    if chars.get(label_end + 1) != Some(&'(') {
        return None;
    }
    let close = chars[label_end + 2..].iter().position(|&c| c == ')')? + label_end + 2;
    let address: String = chars[label_end + 2..close].iter().collect();
    let address = address.split_whitespace().next().unwrap_or_default().trim_matches(['<', '>']).to_string();
    Some((label_end, address, close + 1))
}

/// An answer read once: its blocks with their runs. The panel keeps one per line of the roll and
/// reads a line again only when its text changed, so a long conversation costs nothing per frame
/// but the drawing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Parsed {
    blocks: Vec<(Block, Vec<(String, Style)>)>,
}

#[cfg(test)]
thread_local! {
    /// How many times this thread parsed an answer (the panel's cache is tested against it).
    pub(crate) static PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reads `text` into blocks and runs.
pub(crate) fn parse(text: &str) -> Parsed {
    #[cfg(test)]
    PARSES.with(|parses| parses.set(parses.get() + 1));
    let blocks = blocks(text)
        .into_iter()
        .map(|block| {
            let runs = match &block {
                Block::Heading { text, .. } | Block::Paragraph(text) | Block::Quote(text) => spans(text),
                Block::Item { marker, text, .. } => {
                    let mut runs = vec![(format!("{marker} "), Style::default())];
                    runs.extend(spans(text));
                    runs
                }
                Block::Code(code) => vec![(code.clone(), Style { code: true, ..Style::default() })],
                // A table stays monospace text, its cells' emphasis read (`**done**` as bold).
                Block::Table(table) => spans(table).into_iter().map(|(text, style)| (text, Style { code: true, ..style })).collect(),
                Block::Rule => Vec::new(),
            };
            (block, runs)
        })
        .collect();
    Parsed { blocks }
}

/// Draws a parsed answer at `size` points.
pub(crate) fn show(ui: &mut egui::Ui, parsed: &Parsed, size: f32) {
    let looks = Looks::of(ui, size);
    for (index, (block, runs)) in parsed.blocks.iter().enumerate() {
        if index > 0 {
            // A heading starts a section: more room above it than between two paragraphs.
            ui.add_space(if matches!(block, Block::Heading { .. }) { 10.0 } else { 6.0 });
        }
        match block {
            Block::Heading { level, .. } => {
                let scale = match level {
                    1 => 1.4,
                    2 => 1.25,
                    3 => 1.12,
                    _ => 1.0,
                };
                let heading = Looks { size: size * scale, strong_always: true, ..looks.clone() };
                ui.label(heading.job(runs));
            }
            Block::Paragraph(_) => {
                ui.label(looks.job(runs));
            }
            Block::Item { depth, .. } => {
                let left = 6.0 + 14.0 * *depth as f32;
                egui::Frame::new().inner_margin(egui::Margin { left: left as i8, ..egui::Margin::ZERO }).show(ui, |ui| {
                    ui.label(looks.job(runs));
                });
            }
            Block::Quote(_) => {
                let quote = Looks { color: crate::contrast::quiet(ui.visuals(), ui.visuals().panel_fill), ..looks.clone() };
                let shown = egui::Frame::new().inner_margin(egui::Margin { left: 10, ..egui::Margin::ZERO }).show(ui, |ui| {
                    ui.label(quote.job(runs));
                });
                let rect = shown.response.rect;
                let stroke = egui::Stroke::new(2.0, ui.visuals().weak_text_color().gamma_multiply(0.6));
                ui.painter().vline(rect.left() + 3.0, rect.y_range(), stroke);
            }
            Block::Code(_) | Block::Table(_) => {
                egui::Frame::new().fill(ui.visuals().code_bg_color).inner_margin(6.0).corner_radius(4.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(looks.job(runs));
                });
            }
            Block::Rule => {
                // A line in the weak text colour: the separator's own stroke vanishes on the dark theme.
                let width = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 9.0), egui::Sense::hover());
                let stroke = egui::Stroke::new(1.0, ui.visuals().weak_text_color().gamma_multiply(0.6));
                ui.painter().hline(rect.x_range(), rect.center().y, stroke);
            }
        }
    }
}

/// How the runs of one block are drawn.
#[derive(Clone)]
struct Looks {
    size: f32,
    color: egui::Color32,
    strong: egui::Color32,
    code_bg: egui::Color32,
    address: egui::Color32,
    /// The face for code: the monospace family when the app has one, else the body's.
    mono: egui::FontFamily,
    /// The face for bold: the app's `bold` or `semibold` family (the suite's themes register one),
    /// else the body's, with only the strong colour to set it apart.
    bold: egui::FontFamily,
    strong_always: bool,
}

/// The bold family an app registered, if any.
pub(crate) fn bold_family(families: &[egui::FontFamily]) -> egui::FontFamily {
    ["bold", "semibold"]
        .into_iter()
        .map(|name| egui::FontFamily::Name(name.into()))
        .find(|family| families.contains(family))
        .unwrap_or(egui::FontFamily::Proportional)
}

impl Looks {
    fn of(ui: &egui::Ui, size: f32) -> Self {
        let visuals = ui.visuals();
        let families = ui.ctx().fonts(|fonts| fonts.families());
        Self {
            size,
            color: visuals.text_color(),
            strong: visuals.strong_text_color(),
            code_bg: visuals.code_bg_color,
            address: crate::contrast::quiet(visuals, visuals.panel_fill),
            mono: if families.contains(&egui::FontFamily::Monospace) { egui::FontFamily::Monospace } else { egui::FontFamily::Proportional },
            bold: bold_family(&families),
            strong_always: false,
        }
    }

    fn job(&self, runs: &[(String, Style)]) -> egui::text::LayoutJob {
        let mut job = egui::text::LayoutJob::default();
        for (text, style) in runs {
            let strong = style.strong || self.strong_always;
            let family = if style.code {
                self.mono.clone()
            } else if strong {
                self.bold.clone()
            } else {
                egui::FontFamily::Proportional
            };
            let size = if style.code { self.size * 0.92 } else { self.size };
            let color = if style.address {
                self.address
            } else if strong {
                self.strong
            } else {
                self.color
            };
            let format = egui::TextFormat {
                font_id: egui::FontId::new(size, family),
                color,
                background: if style.code { self.code_bg } else { egui::Color32::TRANSPARENT },
                italics: style.italic,
                strikethrough: if style.strike { egui::Stroke::new(1.0, color) } else { egui::Stroke::NONE },
                ..Default::default()
            };
            // Inline code may wrap at its spaces: no-break spaces would keep it whole, but a selection
            // copied from it would then carry them into a terminal.
            job.append(text, 0.0, format);
        }
        job
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> String {
        spans(text).into_iter().map(|(text, _)| text).collect()
    }

    fn styled(text: &str, style: Style) -> Vec<String> {
        spans(text).into_iter().filter(|(_, s)| *s == style).map(|(text, _)| text).collect()
    }

    #[test]
    fn the_blocks_of_a_typical_answer() {
        let answer = "# Title\n\nA paragraph\nthat goes on.\n\n- one\n  - nested\n2. two\n\n> quoted\n> more\n\n```rust\nfn x() {}\n```\n\n| a | b |\n|---|---|\n\n---";
        assert_eq!(
            blocks(answer),
            vec![
                Block::Heading { level: 1, text: "Title".into() },
                Block::Paragraph("A paragraph\nthat goes on.".into()),
                Block::Item { depth: 0, marker: "•".into(), text: "one".into() },
                Block::Item { depth: 1, marker: "•".into(), text: "nested".into() },
                Block::Item { depth: 0, marker: "2.".into(), text: "two".into() },
                Block::Quote("quoted\nmore".into()),
                Block::Code("fn x() {}".into()),
                Block::Table("| a | b |\n|---|---|".into()),
                Block::Rule,
            ]
        );
    }

    #[test]
    fn an_open_fence_is_code_to_the_end() {
        assert_eq!(blocks("Here:\n```\nlet a = 1;\nlet b"), vec![Block::Paragraph("Here:".into()), Block::Code("let a = 1;\nlet b".into())]);
    }

    #[test]
    fn a_hash_without_a_space_is_not_a_heading() {
        assert_eq!(blocks("#hashtag"), vec![Block::Paragraph("#hashtag".into())]);
    }

    #[test]
    fn emphasis_code_and_links_lose_their_signs() {
        assert_eq!(plain("**bold** and *it* and _it_ and `x*y` and ~~gone~~"), "bold and it and it and x*y and gone");
        assert_eq!(styled("a **b** c", Style { strong: true, ..Style::default() }), vec!["b"]);
        assert_eq!(styled("a *b* c", Style { italic: true, ..Style::default() }), vec!["b"]);
        assert_eq!(styled("***both***", Style { strong: true, italic: true, ..Style::default() }), vec!["both"]);
        assert_eq!(styled("**bold *and it***", Style { strong: true, italic: true, ..Style::default() }), vec!["and it"]);
        assert_eq!(styled("use `a_b`", Style { code: true, ..Style::default() }), vec!["a_b"]);
        assert_eq!(plain("see [the docs](https://example.com) now"), "see the docs (https://example.com) now");
        assert_eq!(plain("<https://example.com>"), "https://example.com");
    }

    #[test]
    fn bold_uses_the_apps_bold_family_when_there_is_one() {
        use egui::FontFamily;
        assert_eq!(bold_family(&[FontFamily::Proportional, FontFamily::Name("semibold".into())]), FontFamily::Name("semibold".into()));
        assert_eq!(
            bold_family(&[FontFamily::Name("semibold".into()), FontFamily::Name("bold".into())]),
            FontFamily::Name("bold".into()),
            "bold before semibold"
        );
        assert_eq!(bold_family(&[FontFamily::Proportional, FontFamily::Monospace]), FontFamily::Proportional);
    }

    /// Roughly 20,000 characters of a typical answer, read once; prints the time (`--nocapture`).
    #[test]
    fn a_long_answer_parses_quickly() {
        let section = "## Section\n\nA paragraph with **bold**, *italic*, `code` and a [link](https://example.com) that goes on for a while.\n\n- an item\n- another **item**\n  - nested\n\n```\nlet x = 1;\n```\n\n";
        let answer = section.repeat(20_000 / section.len() + 1);
        let started = std::time::Instant::now();
        let parsed = parse(&answer);
        let took = started.elapsed();
        println!("parse of {} chars: {took:?} ({} blocks)", answer.chars().count(), parsed.blocks.len());
        assert!(!parsed.blocks.is_empty());
    }

    #[test]
    fn unclosed_or_loose_signs_stay_as_written() {
        for text in ["And **half", "2 * 3 * 4", "snake_case_name", "a ` lone tick", "price: $5 * 2", "[not a link]", "*", "**"] {
            assert_eq!(plain(text), text, "{text}");
        }
        assert_eq!(plain(r"\*not italic\*"), "*not italic*");
    }
}
