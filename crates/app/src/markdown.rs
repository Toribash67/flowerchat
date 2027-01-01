//! Chat messages as Markdown: read, and drawn.
//!
//! People write chat, not documents: a web address is typed as it is and
//! expected to be a link, and a new line is expected to stay one. Neither
//! is so in Markdown, so [`prepare`] rewrites a message to say what its
//! writer meant, once, when it arrives. [`draw`] then shows it. And since
//! the message is somebody else's, nothing in it is fetched, and what its
//! links may open is held to what a browser shows.

use std::ops::Range;

use egui::text::{LayoutJob, TextFormat};
use std::sync::Arc;

use egui::emath::GuiRounding as _;
use egui::text_selection::LabelSelectionState;
use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Rect, RichText,
    ScrollArea, Sense, Stroke, Ui, Vec2, WidgetInfo, WidgetType,
};
use egui_phosphor::regular as icon;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::math::{self, Formula};
use crate::pictures::{Thumb, Thumbs};
use crate::theme;
use crate::typst;

/// Rewrites `text` so that it reads as chat when drawn as Markdown: web
/// addresses become links, a line break stays a line break, and a picture
/// that Markdown would fetch from the address given becomes a link there.
/// Code is left as it was written.
pub fn prepare(text: &str) -> String {
    let text = &without_false_math(&with_dollars(&with_lines_of_typst(text)));
    // What to put in, and where. A picture's exclamation mark is taken out.
    let mut insert: Vec<(usize, &str)> = Vec::new();
    let mut remove: Vec<usize> = Vec::new();
    // Where an address is not to be touched: in code, and where it is a
    // link already.
    let mut taken: Vec<Range<usize>> = Vec::new();
    for (event, range) in Parser::new_ext(text, OPTIONS).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::HtmlBlock)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Html(_)
            | Event::InlineHtml(_) => taken.push(range),
            Event::Start(Tag::Image { .. }) => {
                if text[range.clone()].starts_with('!') {
                    remove.push(range.start);
                }
                taken.push(range);
            }
            // A backslash at the end of a line makes its break a hard one.
            Event::SoftBreak => insert.push((range.start, "\\")),
            _ => {}
        }
    }
    for address in addresses(text) {
        if !taken.iter().any(|taken| overlap(taken, &address)) {
            insert.push((address.start, "<"));
            insert.push((address.end, ">"));
        }
    }
    // Where two meet, an address is closed before the line is broken, and
    // the next one is opened after.
    let order = |piece: &str| [">", "\\", "<"].iter().position(|known| *known == piece);
    insert.sort_by_key(|(at, piece)| (*at, order(piece)));

    let mut prepared = String::with_capacity(text.len() + insert.len() * 2);
    let mut insert = insert.into_iter().peekable();
    for (at, character) in text.char_indices() {
        while let Some((_, piece)) = insert.next_if(|(place, _)| *place <= at) {
            prepared.push_str(piece);
        }
        if !remove.contains(&at) {
            prepared.push(character);
        }
    }
    prepared.extend(insert.map(|(_, piece)| piece));
    prepared
}

/// Rewrites math written the way LaTeX has it, between `\(` and `\)` in
/// a line of text and between `\[` and `\]` on lines of its own, to math
/// between dollar signs, which is what is read. Markdown takes those
/// backslashes for a way of writing the brackets themselves, which hardly
/// anyone needs in a chat, while math is often pasted in written so.
/// Code is left as it was written.
fn with_dollars(text: &str) -> String {
    if !text.contains("\\(") && !text.contains("\\[") {
        return text.to_owned();
    }
    let taken = untouchable(text);
    let mut rewritten = String::with_capacity(text.len());
    // How far the text has been copied, and how far it has been read.
    let (mut copied, mut at) = (0, 0);
    while let Some(found) = text[at..].find('\\') {
        let open = at + found;
        let (close, dollars) = match text[open + 1..].chars().next() {
            Some('(') => ("\\)", "$"),
            Some('[') => ("\\]", "$$"),
            // A backslash before a backslash is one written out, and
            // opens nothing.
            Some('\\') => {
                at = open + 2;
                continue;
            }
            _ => {
                at = open + 1;
                continue;
            }
        };
        at = open + 2;
        let Some(length) = text[at..].find(close) else {
            continue;
        };
        let whole = open..at + length + 2;
        // In a quote, each line of the formula begins with the quote's
        // mark, which is no part of it.
        let inner: Vec<&str> = text[at..at + length]
            .split('\n')
            .enumerate()
            .map(|(number, line)| {
                let unmarked = line.trim_start().trim_start_matches(['>', ' ']);
                if number > 0 && line.trim_start().starts_with('>') {
                    unmarked
                } else {
                    line
                }
            })
            .collect();
        let inner = inner.join("\n");
        let inner = inner.trim();
        let apart = dollars == "$$" || stands_apart(text, &whole);
        if inner.is_empty()
            || inner.contains('$')
            || inner.lines().any(|line| line.trim().is_empty())
            || !apart
            || !braces_pair_up(inner)
            || taken.iter().any(|taken| overlap(taken, &whole))
        {
            continue;
        }
        rewritten.push_str(&text[copied..open]);
        rewritten.push_str(dollars);
        rewritten.push_str(LATEX);
        rewritten.push_str(inner);
        rewritten.push_str(dollars);
        copied = whole.end;
        at = whole.end;
    }
    rewritten.push_str(&text[copied..]);
    rewritten
}

/// Rewrites a formula written the way Typst has one on lines of its own,
/// with a space inside each of its dollar signs as in `$ x^2 $`, to one
/// between two dollar signs at each end, which is what is read. Only
/// where the formula is all there is on its line or lines: a dollar sign
/// with a space after it in the middle of a sentence is money. In a
/// quote, the quote's marks come before it.
fn with_lines_of_typst(text: &str) -> String {
    if !text.contains("$ ") && !text.contains("$\n") {
        return text.to_owned();
    }
    // A line without what sets it in and marks it as quoted.
    fn unmarked(line: &str) -> &str {
        line.trim_start_matches([' ', '\t', '>'])
    }
    let taken = untouchable(text);
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        lines.push((offset, line));
        offset += line.len();
    }
    let mut rewritten = String::with_capacity(text.len());
    let mut at = 0;
    'lines: while at < lines.len() {
        let (offset, line) = lines[at];
        let marks = line.len() - unmarked(line).len();
        let quoted = line[..marks].contains('>');
        let opening = line[marks..].trim_end();
        let dollar = offset + marks;
        let opens = (opening == "$" || opening.starts_with("$ "))
            && !taken.iter().any(|taken| taken.contains(&dollar));
        if opens {
            // The formula with its dollar signs, as far as it is read.
            let mut formula = String::new();
            for (place, (_, line)) in lines.iter().enumerate().skip(at) {
                let first = place == at;
                let line = match (first, quoted) {
                    (true, _) => &line[marks..],
                    (false, true) => unmarked(line),
                    (false, false) => line,
                };
                let closing = line.trim();
                if !first && closing.is_empty() {
                    break;
                }
                formula.push_str(line);
                // The dollar sign that closes is another than the one
                // that opened.
                let closes = if first {
                    closing.ends_with(" $") && closing.len() > 2
                } else {
                    closing == "$" || closing.ends_with(" $")
                };
                if closes {
                    let whole = formula.trim();
                    let inner = whole[1..whole.len() - 1].trim();
                    if inner.is_empty() || inner.contains('$') || !braces_pair_up(inner) {
                        break;
                    }
                    rewritten.push_str(&lines[at].1[..marks]);
                    rewritten.push_str("$$");
                    rewritten.push_str(inner);
                    rewritten.push_str("$$");
                    if formula.ends_with('\n') {
                        rewritten.push('\n');
                    }
                    at = place + 1;
                    continue 'lines;
                }
            }
        }
        rewritten.push_str(line);
        at += 1;
    }
    rewritten
}

/// Where `text` is code, or math already, or HTML: what is not looked
/// into for math written another way.
fn untouchable(text: &str) -> Vec<Range<usize>> {
    Parser::new_ext(text, OPTIONS)
        .into_offset_iter()
        .filter(|(event, _)| {
            matches!(
                event,
                Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock)
                    | Event::Code(_)
                    | Event::InlineMath(_)
                    | Event::DisplayMath(_)
                    | Event::Html(_)
                    | Event::InlineHtml(_)
            )
        })
        .map(|(_, range)| range)
        .collect()
}

/// Whether every brace in `tex` that opens is closed, and none closes
/// that was not opened. Markdown reads nothing else as a formula. A brace
/// after a backslash is one written out.
fn braces_pair_up(tex: &str) -> bool {
    let mut depth = 0_usize;
    let mut characters = tex.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => {
                characters.next();
            }
            '{' => depth += 1,
            '}' => match depth.checked_sub(1) {
                Some(less) => depth = less,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

/// Puts a backslash before each dollar sign that Markdown would open a
/// formula at where there is none: see [`stands_apart`]. Then it is a
/// dollar sign and nothing more, and what follows it is read as it would
/// have been without it: Markdown takes `$5, as in \`$HOME\`` for a formula
/// that ends inside the code, and the code is then no longer code.
///
/// One at a time, since each changes how the rest is read. A message
/// with more of them than [`MOST_FALSE_MATH`] keeps the rest as Markdown
/// reads them, and [`read`] shows those as they were written.
fn without_false_math(text: &str) -> String {
    let mut text = text.to_owned();
    if !text.contains('$') {
        return text;
    }
    for _ in 0..MOST_FALSE_MATH {
        let opened = Parser::new_ext(&text, OPTIONS)
            .into_offset_iter()
            .find(|(event, range)| {
                matches!(event, Event::InlineMath(_)) && !stands_apart(&text, range)
            })
            .map(|(_, range)| range.start);
        match opened {
            Some(at) => text.insert(at, '\\'),
            None => break,
        }
    }
    text
}

/// How many dollar signs that open no formula are taken care of in one
/// message.
const MOST_FALSE_MATH: usize = 64;

fn overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Where the web addresses in `text` are: whatever starts with `http://`
/// or `https://` at the start of a word, up to the next space, without the
/// punctuation of the sentence around it.
fn addresses(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("http").map(|at| at + from) {
        from = at + 4;
        let rest = &text[at..];
        let scheme = ["https://", "http://"]
            .into_iter()
            .find(|scheme| rest.starts_with(scheme));
        let mid_word = text[..at]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        let Some(scheme) = scheme.filter(|_| !mid_word) else {
            continue;
        };
        let end = rest
            .find(|c: char| c.is_whitespace() || c.is_control() || "<>\"`".contains(c))
            .unwrap_or(rest.len());
        let mut address = &rest[..end];
        while let Some(last) = address.chars().next_back() {
            // A closing bracket belongs to the address if it closes one
            // that was opened in it, as in many an encyclopedia's.
            let closes =
                |open: char| address.matches(open).count() >= address.matches(last).count();
            let ours = match last {
                ')' => closes('('),
                ']' => closes('['),
                '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '}' | '*' | '_' | '~' => false,
                _ => true,
            };
            if ours {
                break;
            }
            address = &address[..address.len() - last.len_utf8()];
        }
        if address.len() > scheme.len() {
            found.push(at..at + address.len());
            from = at + address.len();
        }
    }
    found
}

/// Whether a click on a link in a message may open `url`. Web pages and
/// letters only: not files, and not whatever else a program on this
/// machine has made itself the handler of.
pub fn may_open(url: &str) -> bool {
    let url = url.trim_start().to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
}

/// Whether `url` is the web address of a picture, going by how it ends:
/// such a link has its picture shown under the message it is in.
pub fn is_picture_address(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    let Some(rest) = ["https://", "http://"]
        .iter()
        .find_map(|scheme| lower.strip_prefix(scheme))
    else {
        return false;
    };
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    match path.split_once('/') {
        Some((host, name)) => !host.is_empty() && crate::model::is_picture(name),
        None => false,
    }
}

/// The web addresses of the pictures a message links to, each once.
pub fn picture_addresses(text: &str) -> Vec<String> {
    fn gather(blocks: &[Block], found: &mut Vec<String>) {
        for block in blocks {
            match block {
                Block::Paragraph(text) | Block::Heading(_, text) => {
                    for url in linked_pictures(text) {
                        if !found.iter().any(|known| known == url) {
                            found.push(url.to_owned());
                        }
                    }
                }
                Block::Quote(blocks) => gather(blocks, found),
                Block::List(_, items) => items.iter().for_each(|item| gather(item, found)),
                Block::Code { .. } | Block::Rule => {}
            }
        }
    }
    let mut found = Vec::new();
    gather(&read(text), &mut found);
    found
}

/// The pictures that a stretch of text links to, each once, in order.
fn linked_pictures(text: &[Inline]) -> Vec<&str> {
    let mut found: Vec<&str> = Vec::new();
    for piece in text {
        if let Inline::Text {
            link: Some(url), ..
        } = piece
            && is_picture_address(url)
            && !found.contains(&url.as_str())
        {
            found.push(url);
        }
    }
    found
}

// --- Reading ---------------------------------------------------------------

/// What of Markdown a message may use, and math between dollar signs
/// besides. Tables are left out: in a chat a line with bars in it is more
/// often just that.
const OPTIONS: Options = Options::ENABLE_STRIKETHROUGH.union(Options::ENABLE_MATH);

/// A piece of a message that stands on its own.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// With its level, from 1.
    Heading(u8, Vec<Inline>),
    /// Code on lines of its own, as it was written, and the language it
    /// was said to be in, if any.
    Code {
        language: String,
        code: String,
    },
    Quote(Vec<Block>),
    /// The number the first item has, if the items are numbered, and what
    /// each item holds.
    List(Option<u64>, Vec<Vec<Block>>),
    Rule,
}

/// A stretch of text within a paragraph.
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text {
        text: String,
        look: Look,
        /// Where a click on it leads, if it is a link.
        link: Option<String>,
    },
    /// A formula, as LaTeX: on a line of its own if `display`, and in
    /// the line of text if not.
    ///
    /// `typst` says that it is written the way Typst has it, and is to
    /// be turned into LaTeX first: see [`crate::typst`].
    Math {
        tex: String,
        display: bool,
        typst: bool,
    },
    /// The line ends here.
    Break,
}

/// How a stretch of text is set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub strong: bool,
    pub emphasis: bool,
    pub struck: bool,
    pub code: bool,
}

type Events<'a> = std::iter::Peekable<Box<dyn Iterator<Item = Event<'a>> + 'a>>;

/// Reads a message as Markdown.
pub fn read(text: &str) -> Vec<Block> {
    let events = Parser::new_ext(text, OPTIONS)
        .into_offset_iter()
        .map(move |(event, range)| match event {
            // Shown as it was written.
            Event::InlineMath(_) if !stands_apart(text, &range) => Event::Text(text[range].into()),
            // Four dollar signs in a row are no formula.
            Event::DisplayMath(tex) if tex.trim().is_empty() => Event::Text(text[range].into()),
            event => event,
        });
    let events: Box<dyn Iterator<Item = Event<'_>>> = Box::new(events);
    blocks(&mut events.peekable())
}

/// Whether what Markdown takes for a formula, at `range` of `text`, is
/// one. A dollar sign is more often money, or the name of a variable in a
/// shell, and Markdown reads `$5-$6` and `$HOME:$PATH` as math. Here a
/// formula stands apart: no letter or digit comes right before the dollar
/// sign that opens it, nor right after the one that closes it.
fn stands_apart(text: &str, range: &Range<usize>) -> bool {
    let before = text[..range.start].chars().next_back();
    let after = text[range.end..].chars().next();
    !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
}

/// Reads blocks up to and including the end of whatever holds them.
fn blocks(events: &mut Events<'_>) -> Vec<Block> {
    let mut read = Vec::new();
    loop {
        // Text straight in a list item, with no paragraph around it, is
        // how a list without blank lines between its items comes.
        if events.peek().is_some_and(is_inline) {
            read.push(Block::Paragraph(inlines(events, true)));
            continue;
        }
        match events.next() {
            None | Some(Event::End(_)) => return read,
            Some(Event::Start(Tag::Paragraph)) => {
                read.push(Block::Paragraph(inlines(events, false)));
            }
            Some(Event::Start(Tag::Heading { level, .. })) => {
                read.push(Block::Heading(level as u8, inlines(events, false)));
            }
            Some(Event::Start(Tag::CodeBlock(kind))) => {
                let language = match kind {
                    CodeBlockKind::Fenced(language) => language.trim().to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                let mut code = String::new();
                for event in events.by_ref() {
                    match event {
                        Event::Text(text) => code.push_str(&text),
                        Event::End(_) => break,
                        _ => {}
                    }
                }
                let code = code.trim_end_matches('\n').to_owned();
                read.push(Block::Code { language, code });
            }
            Some(Event::Start(Tag::BlockQuote(_))) => read.push(Block::Quote(blocks(events))),
            Some(Event::Start(Tag::List(first))) => {
                let mut items = Vec::new();
                while let Some(Event::Start(Tag::Item)) = events.next() {
                    items.push(blocks(events));
                }
                read.push(Block::List(first, items));
            }
            Some(Event::Start(Tag::HtmlBlock)) => {
                // Shown as it was written: nothing here acts on HTML.
                let mut html = String::new();
                for event in events.by_ref() {
                    match event {
                        Event::Html(text) | Event::Text(text) => html.push_str(&text),
                        Event::End(_) => break,
                        _ => {}
                    }
                }
                let text = html.trim_end().to_owned();
                read.push(Block::Paragraph(vec![Inline::Text {
                    text,
                    look: Look::default(),
                    link: None,
                }]));
            }
            Some(Event::Rule) => read.push(Block::Rule),
            // Whatever else there is holds blocks, or nothing we show.
            Some(Event::Start(_)) => read.extend(blocks(events)),
            Some(_) => {}
        }
    }
}

/// Whether an event is part of a paragraph's text.
fn is_inline(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Text(_)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::InlineHtml(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::Start(
                Tag::Emphasis
                    | Tag::Strong
                    | Tag::Strikethrough
                    | Tag::Link { .. }
                    | Tag::Image { .. }
            )
            | Event::End(
                TagEnd::Emphasis
                    | TagEnd::Strong
                    | TagEnd::Strikethrough
                    | TagEnd::Link
                    | TagEnd::Image
            )
    )
}

/// Reads the text of a paragraph. One that was opened ends with its end,
/// which is taken. A `bare` one, which was not, ends before whatever is
/// not text, which is left.
fn inlines(events: &mut Events<'_>, bare: bool) -> Vec<Inline> {
    let mut read = Vec::new();
    let mut look = Look::default();
    let mut link: Option<String> = None;
    loop {
        if bare && !events.peek().is_some_and(is_inline) {
            return read;
        }
        let mut text = |text: &str, look: Look| {
            read.push(Inline::Text {
                text: text.to_owned(),
                look,
                link: link.clone(),
            });
        };
        match events.next() {
            None => return read,
            Some(Event::Text(piece) | Event::InlineHtml(piece) | Event::Html(piece)) => {
                text(&piece, look);
            }
            Some(Event::Code(piece)) => text(&piece, Look { code: true, ..look }),
            // Math in the words of a link is shown as it was written: a
            // formula is not a thing to click.
            Some(Event::InlineMath(tex)) if link.is_some() => text(&format!("${tex}$"), look),
            Some(Event::DisplayMath(tex)) if link.is_some() => text(&format!("$${tex}$$"), look),
            Some(Event::InlineMath(tex)) => read.push(formula(&tex, false)),
            Some(Event::DisplayMath(tex)) => read.push(formula(&tex, true)),
            Some(Event::SoftBreak) => text(" ", look),
            Some(Event::HardBreak) => read.push(Inline::Break),
            Some(Event::Start(Tag::Strong)) => look.strong = true,
            Some(Event::End(TagEnd::Strong)) => look.strong = false,
            Some(Event::Start(Tag::Emphasis)) => look.emphasis = true,
            Some(Event::End(TagEnd::Emphasis)) => look.emphasis = false,
            Some(Event::Start(Tag::Strikethrough)) => look.struck = true,
            Some(Event::End(TagEnd::Strikethrough)) => look.struck = false,
            // A picture is not fetched from wherever a message says: it
            // is a link to there.
            Some(Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. })) => {
                link = Some(dest_url.into_string());
            }
            Some(Event::End(TagEnd::Link | TagEnd::Image)) => link = None,
            Some(Event::End(_)) => return read,
            Some(_) => {}
        }
    }
}

/// What [`prepare`] puts first in a formula that was written between the
/// brackets of LaTeX, which says that it is LaTeX whatever it looks like.
/// It is a command that does nothing.
const LATEX: &str = r"\relax ";

/// A formula as it was read. One between dollar signs is Typst unless it
/// looks like LaTeX.
fn formula(tex: &str, display: bool) -> Inline {
    let (tex, marked) = match tex.strip_prefix(LATEX) {
        Some(tex) => (tex, true),
        None => (tex, false),
    };
    Inline::Math {
        tex: tex.to_owned(),
        display,
        typst: !marked && !typst::looks_like_latex(tex),
    }
}

/// A formula as LaTeX, whichever way it was written.
fn as_latex(tex: &str, typst: bool) -> std::borrow::Cow<'_, str> {
    if typst {
        typst::to_latex(tex).into()
    } else {
        tex.into()
    }
}

// --- Drawing ---------------------------------------------------------------

/// Sizes of the headings, from the first level down. In a chat a heading
/// is a line that stands out, not the title of a page.
const HEADINGS: [f32; 3] = [18.0, 16.0, 14.0];
/// How far the items of a list and the lines of a quote are set in.
const INDENT: f32 = 18.0;

/// Draws a message as Markdown: what [`read`] makes of it.
pub fn draw(ui: &mut Ui, text: &str, thumbs: &Thumbs) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        // A line of text is as tall as its text, not as a button.
        ui.spacing_mut().interact_size.y = 0.0;
        draw_blocks(ui, &read(text), thumbs);
    });
}

fn draw_blocks(ui: &mut Ui, blocks: &[Block], thumbs: &Thumbs) {
    let colors = theme::colors();
    for (place, block) in blocks.iter().enumerate() {
        match block {
            Block::Paragraph(text) => {
                draw_text(ui, text, theme::BODY, false);
                for url in linked_pictures(text) {
                    draw_linked_picture(ui, url, thumbs);
                }
            }
            Block::Heading(level, text) => {
                let size = HEADINGS[usize::from(*level - 1).min(HEADINGS.len() - 1)];
                draw_text(ui, text, size, true);
            }
            Block::Code { language, code } => {
                ui.push_id(place, |ui| draw_code(ui, code, language, language));
            }
            Block::Quote(blocks) => {
                let quote = ui.horizontal(|ui| {
                    ui.add_space(INDENT - ui.spacing().item_spacing.x);
                    ui.vertical(|ui| {
                        ui.visuals_mut().override_text_color = Some(colors.muted);
                        draw_blocks(ui, blocks, thumbs);
                    });
                });
                let bar = Rect::from_min_max(
                    quote.response.rect.left_top(),
                    quote.response.rect.left_bottom() + Vec2::new(3.0, 0.0),
                );
                ui.painter().rect_filled(bar, 1.5, colors.border);
            }
            Block::List(first, items) => {
                for (number, item) in items.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        let mark = match first {
                            Some(first) => format!("{}.", first + number as u64),
                            None => "•".to_owned(),
                        };
                        let size = Vec2::new(INDENT, theme::BODY + 4.0);
                        let (spot, _) = ui.allocate_exact_size(size, Sense::hover());
                        ui.painter().text(
                            spot.right_center() - Vec2::new(2.0, 0.0),
                            Align2::RIGHT_CENTER,
                            mark,
                            FontId::proportional(theme::BODY),
                            colors.muted,
                        );
                        ui.vertical(|ui| draw_blocks(ui, item, thumbs));
                    });
                }
            }
            Block::Rule => {
                ui.separator();
            }
        }
    }
}

/// The largest a linked picture is drawn.
const PICTURE_AT_MOST: Vec2 = Vec2::new(420.0, 300.0);

/// Draws the picture a message links to, under the text that links to it,
/// once it has been fetched. A click on it opens what it was fetched from.
fn draw_linked_picture(ui: &mut Ui, url: &str, thumbs: &Thumbs) {
    match thumbs.linked(url) {
        Some(Thumb::Ready(picture)) => {
            let size = picture.size_vec2();
            let most = Vec2::new(
                ui.available_width().min(PICTURE_AT_MOST.x),
                PICTURE_AT_MOST.y,
            );
            let scale = (most.x / size.x).min(most.y / size.y).min(1.0);
            let image = egui::Image::new((picture.id(), size * scale))
                .corner_radius(CornerRadius::same(theme::RADIUS))
                .sense(Sense::click());
            let shown = ui
                .add(image)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(url);
            shown.widget_info(|| {
                WidgetInfo::labeled(WidgetType::Button, true, format!("Open {url}"))
            });
            if shown.clicked() && may_open(url) {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        }
        Some(Thumb::Reading) => {
            let waiting = RichText::new("Fetching the picture…")
                .size(theme::TINY)
                .color(theme::colors().muted);
            ui.label(waiting);
        }
        // What is no picture after all is left as the link it is.
        Some(Thumb::Unreadable) | None => {}
    }
}

/// How much taller the letters of a formula are than those of the text
/// around it: the math fonts are small for their size, and KaTeX sets
/// them this much larger for that.
const MATH_SCALE: f32 = 1.21;

/// Draws the text of a paragraph, wrapping at the width there is. A
/// formula with `$$` around it gets a line of its own, between the text
/// before it and the text after.
fn draw_text(ui: &mut Ui, text: &[Inline], size: f32, heading: bool) {
    let alone = |piece: &Inline| matches!(piece, Inline::Math { display: true, .. });
    let mut rest = text;
    let mut place = 0;
    while !rest.is_empty() {
        let end = rest.iter().position(alone).unwrap_or(rest.len());
        // The break that puts the formula on a line of its own in what
        // was written is not a line of its own here.
        let mut line = &rest[..end];
        while let [Inline::Break, after @ ..] = line {
            line = after;
        }
        while let [before @ .., Inline::Break] = line {
            line = before;
        }
        if !line.is_empty() {
            draw_line(ui, line, size, heading);
        }
        if let Some(Inline::Math { tex, typst, .. }) = rest.get(end) {
            ui.push_id(("formula", place), |ui| {
                draw_formula(ui, tex, *typst, size);
            });
            place += 1;
        }
        rest = &rest[(end + 1).min(rest.len())..];
    }
}

/// Draws text that runs on in lines, with its looks and links. A link
/// is a widget of its own, so that it can be clicked; the text between
/// links is one widget, so that it can be selected as one, and a formula
/// in it is drawn where the text leaves room for it.
fn draw_line(ui: &mut Ui, text: &[Inline], size: f32, heading: bool) {
    let colors = theme::colors();
    let muted = ui.visuals().override_text_color == Some(colors.muted);
    let plain = if muted { colors.muted } else { colors.text };
    // Text beside a formula is set at the middle of its line, which a
    // tall formula makes taller both ways. Other text stays as it was.
    let beside_math = text
        .iter()
        .any(|piece| matches!(piece, Inline::Math { .. }));
    let format = |look: Look, link: bool| {
        let family = if look.code {
            FontFamily::Monospace
        } else if look.strong || heading {
            theme::semibold()
        } else {
            FontFamily::Proportional
        };
        let color = if link { colors.accent } else { plain };
        TextFormat {
            font_id: FontId::new(if look.code { size - 1.0 } else { size }, family),
            color,
            background: if look.code {
                colors.field
            } else {
                Color32::TRANSPARENT
            },
            italics: look.emphasis,
            strikethrough: if look.struck {
                Stroke::new(1.0, color)
            } else {
                Stroke::NONE
            },
            underline: if link {
                Stroke::new(1.0, color)
            } else {
                Stroke::NONE
            },
            valign: if beside_math {
                Align::Center
            } else {
                Align::BOTTOM
            },
            ..Default::default()
        }
    };
    // Why formulas in it are not drawn as such, each reason once.
    let mut failed: Vec<String> = Vec::new();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut rest = text;
        while let Some(first) = rest.first() {
            let link = match first {
                Inline::Text { link, .. } => link.as_ref(),
                Inline::Math { .. } => None,
                Inline::Break => {
                    ui.end_row();
                    rest = &rest[1..];
                    continue;
                }
            };
            // As far as the text goes on to the same place, or to none.
            let length = rest
                .iter()
                .take_while(|next| match next {
                    Inline::Text { link: same, .. } => same.as_ref() == link,
                    Inline::Math { .. } => link.is_none(),
                    Inline::Break => false,
                })
                .count();
            let mut job = LayoutJob::default();
            // The formulas, in the order their places come in the text,
            // each with what was written for it.
            let mut formulas: Vec<(Arc<Formula>, &str)> = Vec::new();
            let mut spoken = String::new();
            for piece in &rest[..length] {
                match piece {
                    Inline::Text { text, look, .. } => {
                        spoken.push_str(text);
                        if beside_math && text.contains(PLACE) {
                            // Only a formula has a place kept for it.
                            let text = text.replace(PLACE, "");
                            job.append(&text, 0.0, format(*look, link.is_some()));
                        } else {
                            job.append(text, 0.0, format(*look, link.is_some()));
                        }
                    }
                    Inline::Math { tex, typst, .. } => {
                        spoken.push_str(tex);
                        let latex = as_latex(tex, *typst);
                        match math::formula(ui.ctx(), &latex, false, size * MATH_SCALE, plain) {
                            Ok(formula) => {
                                keep_place(ui, &mut job, &formula, size);
                                formulas.push((formula, tex));
                            }
                            // Shown as it was written.
                            Err(reason) => {
                                failed.push(reason);
                                let code = Look {
                                    code: true,
                                    ..Look::default()
                                };
                                job.append(&format!("${tex}$"), 0.0, format(code, false));
                            }
                        }
                    }
                    Inline::Break => {}
                }
            }
            rest = &rest[length..];
            match link {
                None if formulas.is_empty() => {
                    ui.label(job);
                }
                None => draw_with_formulas(ui, job, &formulas, size, &spoken),
                Some(url) => {
                    let clicked = ui.link(job).on_hover_text(url).clicked();
                    // The link is somebody else's to write. A click on
                    // it opens a web page, or nothing.
                    if clicked && may_open(url) {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                }
            }
        }
    });
    failed.dedup();
    for reason in failed {
        draw_reason(ui, &reason);
    }
}

/// What keeps a formula's place in a line of text: two of the character
/// that joins words, which is as wide as nothing, shows as nothing and is
/// not a place to break a line. The room for the formula is put between
/// the two, and what is written right after a formula stays with it.
///
/// Measured in egui 0.36: the space a format adds between letters is
/// added before each letter it applies to, the first one too.
const PLACE: char = '\u{2060}';

/// Keeps a place for `formula` at the end of `job`.
fn keep_place(ui: &Ui, job: &mut LayoutJob, formula: &Formula, size: f32) {
    let font_id = FontId::proportional(size);
    let line = ui.fonts_mut(|fonts| fonts.row_height(&font_id));
    // The text is set at the middle of its line, so the room is made the
    // same above the middle and below it: as much as it takes for the
    // formula to stand on the line the text is written on.
    // The clear edge of the picture takes no room.
    let above = formula.baseline - formula.edge - from_middle_to_baseline(ui, &font_id);
    let below = formula.size.y - 2.0 * formula.edge - above;
    let before = TextFormat {
        font_id,
        color: Color32::TRANSPARENT,
        line_height: Some((2.0 * above.max(below)).max(line)),
        valign: Align::Center,
        ..Default::default()
    };
    let after = TextFormat {
        extra_letter_spacing: formula.size.x - 2.0 * formula.edge,
        ..before.clone()
    };
    let place = PLACE.encode_utf8(&mut [0; 4]).to_owned();
    job.append(&place, 0.0, before);
    job.append(&place, 0.0, after);
}

/// How far below the middle of a line of text in `font_id` the line its
/// letters stand on runs.
fn from_middle_to_baseline(ui: &Ui, font_id: &FontId) -> f32 {
    let galley =
        ui.fonts_mut(|fonts| fonts.layout_no_wrap("x".into(), font_id.clone(), Color32::WHITE));
    galley
        .rows
        .first()
        .and_then(|row| {
            row.row
                .glyphs
                .first()
                .map(|glyph| glyph.pos.y - row.row.size.y / 2.0)
        })
        .unwrap_or(0.0)
}

/// Draws text with formulas in it: the text as a label, and each formula
/// over the space that keeps its place. With the pointer on a formula,
/// what was written for it is shown, which is how one learns to write
/// what someone else wrote.
fn draw_with_formulas(
    ui: &mut Ui,
    job: LayoutJob,
    formulas: &[(Arc<Formula>, &str)],
    size: f32,
    spoken: &str,
) {
    let (at, galley, response) = egui::Label::new(job).layout_in_ui(ui);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, spoken));
    if !ui.is_rect_visible(response.rect) {
        return;
    }
    let color = ui.visuals().text_color();
    if ui.style().interaction.selectable_labels {
        LabelSelectionState::label_text_selection(
            ui,
            &response,
            at,
            galley.clone(),
            color,
            Stroke::NONE,
        );
    } else {
        ui.painter()
            .add(egui::epaint::TextShape::new(at, galley.clone(), color));
    }
    // Text is set at the middle of its line, and stands this far below.
    let below_middle = from_middle_to_baseline(ui, &FontId::proportional(size));
    let mut formulas = formulas.iter().enumerate();
    for row in &galley.rows {
        // The first of each two is where the formula begins.
        let places = row.row.glyphs.iter().filter(|glyph| glyph.chr == PLACE);
        for glyph in places.step_by(2) {
            let Some((number, (formula, written))) = formulas.next() else {
                return;
            };
            let line = at.y + row.pos.y + row.row.size.y / 2.0 + below_middle;
            let left = at.x + row.pos.x + glyph.pos.x - formula.edge;
            let corner = egui::Pos2::new(left, line - formula.baseline);
            paint_formula(ui, formula, corner);
            // Only felt by the pointer resting there: the text under it
            // is still selected by dragging over it.
            let drawn = Rect::from_min_size(corner, formula.size);
            ui.interact(drawn, response.id.with(("formula", number)), Sense::hover())
                .on_hover_text(as_written(written));
        }
    }
}

/// What was written for a formula, as the pointer resting on it shows it.
fn as_written(tex: &str) -> egui::RichText {
    egui::RichText::new(tex.trim()).monospace()
}

fn paint_formula(ui: &Ui, formula: &Formula, corner: egui::Pos2) {
    let corner = corner.round_to_pixels(ui.pixels_per_point());
    ui.painter().image(
        formula.texture.id(),
        Rect::from_min_size(corner, formula.size),
        Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// Draws a formula on a line of its own. One too wide for the line can
/// be scrolled to. One that cannot be typeset is shown as it was written.
fn draw_formula(ui: &mut Ui, tex: &str, typst: bool, size: f32) {
    let colors = theme::colors();
    let muted = ui.visuals().override_text_color == Some(colors.muted);
    let color = if muted { colors.muted } else { colors.text };
    let latex = as_latex(tex, typst);
    match math::formula(ui.ctx(), &latex, true, size * MATH_SCALE, color) {
        Ok(formula) => {
            ScrollArea::horizontal().show(ui, |ui| {
                let (space, response) = ui.allocate_exact_size(formula.size, Sense::hover());
                response.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, tex));
                if ui.is_rect_visible(space) {
                    paint_formula(ui, &formula, space.min);
                }
                response.on_hover_text(as_written(tex));
            });
        }
        Err(reason) => {
            draw_code(ui, &format!("$${tex}$$"), "latex", "");
            draw_reason(ui, &reason);
        }
    }
}

/// Says under a formula shown as it was written why it is.
fn draw_reason(ui: &mut Ui, reason: &str) {
    let text = format!("Not shown as math: {reason}");
    let color = theme::colors().muted;
    ui.label(RichText::new(text).size(theme::TINY).color(color));
}

/// The longest name of a language that is shown, in letters.
const LONGEST_NAME: usize = 20;

/// Draws code on lines of its own: as it was written, in a frame, with a
/// button that copies it, and coloured if it says what language it is in
/// and that is one we know. A line too long for the frame can be scrolled
/// to. `named` is the name shown for the language, if any is to be.
fn draw_code(ui: &mut Ui, code: &str, language: &str, named: &str) {
    let colors = theme::colors();
    let frame = Frame::new()
        .fill(colors.field)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::symmetric(10, 8));
    // The language, as it was named.
    let name: String = named
        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .find(|word| !word.is_empty())
        .map(|word| word.chars().take(LONGEST_NAME).collect())
        .unwrap_or_default();
    let name = ui
        .painter()
        .layout_no_wrap(name, FontId::proportional(theme::TINY), colors.muted);
    let corner = 26.0 + name.size().x;
    let framed = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let job = crate::code::job(ui.ctx(), code, language, theme::SMALL);
        // A first line that would run under what is in the corner goes
        // below it.
        let first = ui
            .fonts_mut(|fonts| fonts.layout_job(job.as_ref().clone()))
            .rows
            .first()
            .map_or(0.0, |row| row.row.size.x);
        if first > ui.available_width() - corner {
            ui.add_space(18.0);
        }
        ScrollArea::horizontal().show(ui, |ui| {
            ui.add(egui::Label::new(job).extend());
        });
    });
    // Over the corner of the frame, and not part of what it lays out.
    let frame = framed.response.rect;
    let spot = Rect::from_min_size(frame.right_top() + Vec2::new(-26.0, 4.0), Vec2::splat(22.0));
    let name_at = spot.left_center() - Vec2::new(name.size().x + 2.0, name.size().y / 2.0);
    ui.painter().galley(name_at, name, colors.muted);
    let button = ui.interact(spot, ui.id().with("copy"), Sense::click());
    button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Copy code"));
    if button.hovered() {
        ui.painter().rect_filled(
            spot,
            CornerRadius::same(theme::RADIUS),
            colors.control_hover,
        );
    }
    ui.painter().text(
        spot.center(),
        Align2::CENTER_CENTER,
        icon::COPY,
        FontId::proportional(15.0),
        colors.muted,
    );
    if button.on_hover_text("Copy").clicked() {
        ui.ctx().copy_text(code.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Inline {
        styled(text, Look::default())
    }

    fn styled(text: &str, look: Look) -> Inline {
        Inline::Text {
            text: text.into(),
            look,
            link: None,
        }
    }

    #[test]
    fn the_pictures_a_message_links_to_are_found() {
        for url in [
            "https://example.org/a.png",
            "http://example.org/b/c.JPG?size=large#top",
            "https://example.org/cat.webp",
        ] {
            assert!(is_picture_address(url), "{url}");
        }
        for url in [
            "https://example.org/a.png.exe",
            "https://example.org/page",
            "https://photo.png",
            "https://example.org/?file=a.png",
            "mailto:a.png",
            "file:///C:/a.png",
            "https://example.org/a.svg",
        ] {
            assert!(!is_picture_address(url), "{url}");
        }
        let text = prepare(
            "look https://example.org/a.png and ![this](https://example.org/b.gif),              [again](https://example.org/a.png), not https://example.org/page
             > and https://example.org/c.jpg

`https://example.org/d.png`",
        );
        assert_eq!(
            picture_addresses(&text),
            [
                "https://example.org/a.png",
                "https://example.org/b.gif",
                "https://example.org/c.jpg"
            ]
        );
    }

    #[test]
    fn the_looks_of_text_are_read() {
        let strong = Look {
            strong: true,
            ..Look::default()
        };
        let both = Look {
            emphasis: true,
            ..strong
        };
        let code = Look {
            code: true,
            ..Look::default()
        };
        let struck = Look {
            struck: true,
            ..Look::default()
        };
        assert_eq!(
            read("a **b *c*** `d` ~~e~~"),
            [Block::Paragraph(vec![
                plain("a "),
                styled("b ", strong),
                styled("c", both),
                plain(" "),
                styled("d", code),
                plain(" "),
                styled("e", struck),
            ])]
        );
    }

    #[test]
    fn links_are_read_with_where_they_lead() {
        let link = |text: &str, url: &str| Inline::Text {
            text: text.into(),
            look: Look::default(),
            link: Some(url.into()),
        };
        assert_eq!(
            read(&prepare(
                "see https://example.org/a_b, or [here](http://example.com)"
            )),
            [Block::Paragraph(vec![
                plain("see "),
                link("https://example.org/a_b", "https://example.org/a_b"),
                plain(", or "),
                link("here", "http://example.com"),
            ])]
        );
    }

    #[test]
    fn code_on_its_own_lines_is_kept_as_written() {
        let text = "before\n```rust\nfn main() {\n    **not bold**\n}\n```\nafter";
        assert_eq!(
            read(&prepare(text)),
            [
                Block::Paragraph(vec![plain("before")]),
                Block::Code {
                    language: "rust".into(),
                    code: "fn main() {\n    **not bold**\n}".into()
                },
                Block::Paragraph(vec![plain("after")]),
            ]
        );
        // With no language named, and set in by four spaces.
        for text in ["```\nlet x = 1;\n```", "    let x = 1;"] {
            assert_eq!(
                read(&prepare(text)),
                [Block::Code {
                    language: String::new(),
                    code: "let x = 1;".into()
                }]
            );
        }
    }

    fn math(tex: &str) -> Inline {
        Inline::Math {
            tex: tex.into(),
            display: false,
            typst: !typst::looks_like_latex(tex),
        }
    }

    fn math_alone(tex: &str) -> Inline {
        Inline::Math {
            tex: tex.into(),
            display: true,
            typst: !typst::looks_like_latex(tex),
        }
    }

    #[test]
    fn math_is_read_between_dollar_signs() {
        assert_eq!(
            read(&prepare(r"so $e^{i\pi} + 1 = 0$, and $x_1 * y_2 * z$.")),
            [Block::Paragraph(vec![
                plain("so "),
                math(r"e^{i\pi} + 1 = 0"),
                plain(", and "),
                // Nothing in a formula is Markdown.
                math("x_1 * y_2 * z"),
                plain("."),
            ])]
        );
        assert_eq!(
            read(&prepare(
                "the roots are\n$$x = \\frac{-b}{2a}$$\nand that is all"
            )),
            [Block::Paragraph(vec![
                plain("the roots are"),
                Inline::Break,
                math_alone(r"x = \frac{-b}{2a}"),
                Inline::Break,
                plain("and that is all"),
            ])]
        );
        // A formula may take several lines.
        assert_eq!(
            read(&prepare("$$\na = b \\\\\nc = d\n$$")),
            [Block::Paragraph(vec![math_alone("\na = b \\\\\nc = d\n")])]
        );
        // In code it is code, and in a link it is the link's words.
        assert_eq!(
            read(&prepare("`$x$`")),
            [Block::Paragraph(vec![styled(
                "$x$",
                Look {
                    code: true,
                    ..Look::default()
                }
            )])]
        );
        let linked = read(&prepare("[$x$](https://example.org)"));
        let [Block::Paragraph(pieces)] = &linked[..] else {
            panic!("{linked:?}");
        };
        assert!(pieces.iter().all(|piece| matches!(
            piece,
            Inline::Text { link: Some(url), .. } if url == "https://example.org"
        )));
    }

    /// What a message says, with each formula in it between ‹ and ›.
    fn said(text: &str) -> String {
        fn walk(blocks: &[Block], said: &mut String) {
            for block in blocks {
                match block {
                    Block::Paragraph(pieces) | Block::Heading(_, pieces) => {
                        for piece in pieces {
                            match piece {
                                Inline::Text { text, .. } => said.push_str(text),
                                Inline::Math { tex, .. } => {
                                    said.push('‹');
                                    said.push_str(tex);
                                    said.push('›');
                                }
                                Inline::Break => said.push('\n'),
                            }
                        }
                    }
                    Block::Code { code, .. } => said.push_str(code),
                    Block::Quote(blocks) => walk(blocks, said),
                    Block::List(_, items) => items.iter().for_each(|item| walk(item, said)),
                    Block::Rule => {}
                }
            }
        }
        let mut said = String::new();
        walk(&read(&prepare(text)), &mut said);
        said
    }

    #[test]
    fn money_and_shell_variables_are_not_math() {
        for text in [
            "it cost $5 and then $6",
            "I have $10. You have $20.",
            "from $5-$6 a head",
            "$5/$6",
            "US$5 and US$6",
            "5$-10$ each",
            "echo $PATH:$HOME",
            "$HOME/bin:$PATH",
            "$a,$b",
            "a$x$ b",
            "a $x$b",
            "a $ x $ b",
            "\\$5 and \\$6",
            // Markdown ends a formula at the dollar sign in the code.
            "$6, `$x$` is code",
            "it is $5, as in `$HOME/bin`",
        ] {
            let shown = said(text);
            assert!(!shown.contains('‹'), "{text} became {shown}");
            assert_eq!(shown, text.replace(['\\', '`'], ""), "{text}");
        }
        for (text, shown) in [
            ("($x$)", "(‹x›)"),
            ("$x$, $y$; $z$.", "‹x›, ‹y›; ‹z›."),
            ("$1$", "‹1›"),
            ("is $x$?", "is ‹x›?"),
            ("$a$-$b$", "‹a›-‹b›"),
        ] {
            assert_eq!(said(text), shown, "{text}");
        }
    }

    #[test]
    fn math_is_typst_unless_it_looks_like_latex() {
        let notations = |text: &str| -> Vec<(String, bool, bool)> {
            let read = read(&prepare(text));
            let [Block::Paragraph(pieces)] = &read[..] else {
                panic!("{read:?}");
            };
            pieces
                .iter()
                .filter_map(|piece| match piece {
                    Inline::Math {
                        tex,
                        display,
                        typst,
                    } => Some((tex.clone(), *display, *typst)),
                    _ => None,
                })
                .collect()
        };
        let formula = |tex: &str, display: bool, typst: bool| (tex.to_owned(), display, typst);
        assert_eq!(
            notations(r"$sum_(i=1)^n 1/i^2$ and $\sum_{i=1}^{n} \frac{1}{i^2}$ and $x^{10}$"),
            [
                formula("sum_(i=1)^n 1/i^2", false, true),
                formula(r"\sum_{i=1}^{n} \frac{1}{i^2}", false, false),
                formula("x^{10}", false, false),
            ]
        );
        // Between the brackets of LaTeX it is LaTeX, whatever it looks
        // like: a fraction written with a slash stays one.
        assert_eq!(
            notations(r"\(a/b\) and $a/b$, \[a/b\]"),
            [
                formula("a/b", false, false),
                formula("a/b", false, true),
                formula("a/b", true, false),
            ]
        );
        // The way Typst has a formula on lines of its own.
        assert_eq!(
            notations("$ e^(i pi) + 1 = 0 $"),
            [formula("e^(i pi) + 1 = 0", true, true)]
        );
        assert_eq!(
            notations("so\n$ x &= 1 \\\n  y &= 2 $\nit is"),
            [formula("x &= 1 \\\n  y &= 2", true, true)]
        );
        assert_eq!(notations("$\n  a + b\n$"), [formula("a + b", true, true)]);
        // In the middle of a sentence, a dollar sign with a space after
        // it is money, and so it is in code.
        for text in [
            "I paid 5 $ and he paid 6 $",
            "$ 5 is what it costs",
            "$ 5 $ 6 $",
            "`$ x $`",
            "$ $",
        ] {
            assert_eq!(notations(text), [], "{text}");
        }
        assert_eq!(said("```\n$ x $\n```"), "$ x $");
        // In a quote the quote's marks come first, and what sets a line
        // in stays. After the mark of a list it is not on its own line.
        assert_eq!(
            with_lines_of_typst("> $ x $\n> $\n> a\n> $\n- $ y $\n  $ z $"),
            "> $$x$$\n> $$a$$\n- $ y $\n  $$z$$"
        );
    }

    #[test]
    fn math_between_the_brackets_of_latex_is_read_too() {
        for (text, shown) in [
            (r"so \(x^2\) it is", "so ‹x^2› it is"),
            (r"so \( x^2 \) it is", "so ‹x^2› it is"),
            (r"\[ \frac{1}{2} \]", r"‹\frac{1}{2}›"),
            ("then\n\\[\na = b\n\\]\nfollows", "then\n‹a = b›\nfollows"),
            (r"\(a\) and \(b\), \[c\]", "‹a› and ‹b›, ‹c›"),
            (r"\(\left(x\right)\)", r"‹\left(x\right)›"),
            // Not math: in code, a backslash written out, nothing in it,
            // never closed, and a dollar sign of its own within.
            (r"`\(x\)`", r"\(x\)"),
            ("```\n\\[x\\]\n```", r"\[x\]"),
            (r"\\(x\\)", r"\(x\)"),
            (r"\(\) and \( \)", "() and ( )"),
            (r"\(x and \[y", "(x and [y"),
            (r"\($5\)", "($5)"),
            // Nor with braces that do not pair up, which Markdown would
            // not read as a formula between dollar signs either.
            (r"\(a{\)", "(a{)"),
            (r"\[a}\]", "[a}]"),
            (r"\(a\{\)", r"‹a\{›"),
            // In a quote, the quote's marks are not part of the formula.
            ("> \\[\n> a \\\\\n> b\n> \\]", "‹a \\\\\nb›"),
            // Four dollar signs are no formula.
            ("$$$$", "$$$$"),
        ] {
            assert_eq!(said(text), shown, "{text}");
        }
        // The rest of the message is prepared as ever.
        assert_eq!(
            said("see https://example.org/a_(b) for \\(x\\)\nand more"),
            "see https://example.org/a_(b) for ‹x›\nand more"
        );
    }

    #[test]
    fn lines_lists_quotes_and_headings_are_read() {
        assert_eq!(
            read(&prepare("one\ntwo")),
            [Block::Paragraph(vec![
                plain("one"),
                Inline::Break,
                plain("two")
            ])]
        );
        assert_eq!(
            read("- a\n- b\n\n3. c"),
            [
                Block::List(
                    None,
                    vec![
                        vec![Block::Paragraph(vec![plain("a")])],
                        vec![Block::Paragraph(vec![plain("b")])],
                    ]
                ),
                Block::List(Some(3), vec![vec![Block::Paragraph(vec![plain("c")])]]),
            ]
        );
        assert_eq!(
            read("> quoted\n\n## Heading\n\n---"),
            [
                Block::Quote(vec![Block::Paragraph(vec![plain("quoted")])]),
                Block::Heading(2, vec![plain("Heading")]),
                Block::Rule,
            ]
        );
        // A list within a list, without blank lines.
        assert_eq!(
            read("- a\n  - b"),
            [Block::List(
                None,
                vec![vec![
                    Block::Paragraph(vec![plain("a")]),
                    Block::List(None, vec![vec![Block::Paragraph(vec![plain("b")])]]),
                ]]
            )]
        );
    }

    #[test]
    fn what_is_not_markdown_is_shown_as_written() {
        assert_eq!(
            read("a | b\n--|--\n1 | 2").len(),
            1,
            "a table is a paragraph"
        );
        assert_eq!(
            read("<script>alert(1)</script>"),
            [Block::Paragraph(vec![plain("<script>alert(1)</script>")])]
        );
        assert_eq!(read(""), []);
    }

    #[test]
    fn web_addresses_become_links() {
        assert_eq!(
            prepare("see https://example.org/a_b_c?x=1&y=2."),
            "see <https://example.org/a_b_c?x=1&y=2>."
        );
        assert_eq!(
            prepare("(http://example.org/wiki/Rust_(language)), right?"),
            "(<http://example.org/wiki/Rust_(language)>), right?"
        );
        assert_eq!(
            prepare("https://a.example https://b.example!"),
            "<https://a.example> <https://b.example>!"
        );
        assert_eq!(
            prepare("**https://example.org/_private_**"),
            "**<https://example.org/_private>_**"
        );
    }

    #[test]
    fn what_is_no_address_is_left_alone() {
        for text in [
            "nothing to see",
            "xhttps://example.org",
            "https://",
            "http",
            "[a link already](https://example.org)",
            "<https://example.org>",
            "`curl https://example.org`",
            "```\nGET https://example.org\n```",
            "    indented https://example.org",
        ] {
            assert_eq!(prepare(text), text);
        }
    }

    #[test]
    fn a_new_line_stays_a_new_line() {
        assert_eq!(prepare("one\ntwo"), "one\\\ntwo");
        assert_eq!(prepare("one\n\ntwo"), "one\n\ntwo");
        assert_eq!(
            prepare("https://a.example\nhttps://b.example"),
            "<https://a.example>\\\n<https://b.example>"
        );
        // Not in code, where it is one anyway.
        assert_eq!(prepare("```\none\ntwo\n```"), "```\none\ntwo\n```");
    }

    #[test]
    fn a_picture_is_linked_to_and_not_fetched() {
        assert_eq!(
            prepare("look: ![a cat](https://example.org/cat.png)"),
            "look: [a cat](https://example.org/cat.png)"
        );
    }

    #[test]
    fn text_in_any_script_survives() {
        let text = "räksmörgås 🦐 — 日本語";
        assert_eq!(prepare(text), text);
        assert_eq!(
            prepare("åäö https://example.org/öl 🍺"),
            "åäö <https://example.org/öl> 🍺"
        );
    }

    #[test]
    fn links_open_web_pages_and_nothing_else() {
        assert!(may_open("https://example.org"));
        assert!(may_open("HTTP://EXAMPLE.ORG"));
        assert!(may_open("mailto:robin@example.org"));
        for url in [
            "file:///etc/passwd",
            "C:\\Windows\\System32\\calc.exe",
            "javascript:alert(1)",
            "ms-msdt:/id",
            "example.org",
            "",
        ] {
            assert!(!may_open(url), "{url}");
        }
    }
}
