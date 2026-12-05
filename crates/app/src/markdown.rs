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
use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Rect, RichText, ScrollArea,
    Sense, Stroke, Ui, Vec2, WidgetInfo, WidgetType,
};
use egui_phosphor::regular as icon;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::pictures::{Thumb, Thumbs};
use crate::theme;

/// Rewrites `text` so that it reads as chat when drawn as Markdown: web
/// addresses become links, a line break stays a line break, and a picture
/// that Markdown would fetch from the address given becomes a link there.
/// Code is left as it was written.
pub fn prepare(text: &str) -> String {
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
                Block::Code(_) | Block::Rule => {}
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

/// What of Markdown a message may use. Tables are left out: in a chat a
/// line with bars in it is more often just that.
const OPTIONS: Options = Options::ENABLE_STRIKETHROUGH;

/// A piece of a message that stands on its own.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// With its level, from 1.
    Heading(u8, Vec<Inline>),
    /// Code on lines of its own, as it was written.
    Code(String),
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

type Events<'a> = std::iter::Peekable<Parser<'a>>;

/// Reads a message as Markdown.
pub fn read(text: &str) -> Vec<Block> {
    let mut events = Parser::new_ext(text, OPTIONS).peekable();
    blocks(&mut events)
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
            Some(Event::Start(Tag::CodeBlock(_))) => {
                let mut code = String::new();
                for event in events.by_ref() {
                    match event {
                        Event::Text(text) => code.push_str(&text),
                        Event::End(_) => break,
                        _ => {}
                    }
                }
                read.push(Block::Code(code.trim_end_matches('\n').to_owned()));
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
            Block::Code(code) => ui.push_id(place, |ui| draw_code(ui, code)).inner,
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

/// Draws the text of a paragraph, wrapped to the width there is. A link
/// is a widget of its own, so that it can be clicked; the text between
/// links is one widget, so that it can be selected as one.
fn draw_text(ui: &mut Ui, text: &[Inline], size: f32, heading: bool) {
    let colors = theme::colors();
    let muted = ui.visuals().override_text_color == Some(colors.muted);
    let format = |look: Look, link: bool| {
        let family = if look.code {
            FontFamily::Monospace
        } else if look.strong || heading {
            theme::semibold()
        } else {
            FontFamily::Proportional
        };
        let color = if link {
            colors.accent
        } else if muted {
            colors.muted
        } else {
            colors.text
        };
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
            ..Default::default()
        }
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut rest = text;
        while let Some(first) = rest.first() {
            let Inline::Text { link, .. } = first else {
                ui.end_row();
                rest = &rest[1..];
                continue;
            };
            // As far as the text goes on to the same place, or to none.
            let length = rest
                .iter()
                .take_while(|next| matches!(next, Inline::Text { link: same, .. } if same == link))
                .count();
            let mut job = LayoutJob::default();
            for piece in &rest[..length] {
                if let Inline::Text { text, look, .. } = piece {
                    job.append(text, 0.0, format(*look, link.is_some()));
                }
            }
            rest = &rest[length..];
            match link {
                None => {
                    ui.label(job);
                }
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
}

/// Draws code on lines of its own: as it was written, in a frame, with a
/// button that copies it. A line too long for the frame can be scrolled
/// to.
fn draw_code(ui: &mut Ui, code: &str) {
    let colors = theme::colors();
    let frame = Frame::new()
        .fill(colors.field)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::symmetric(10, 8));
    let framed = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::horizontal().show(ui, |ui| {
            let text = RichText::new(code).monospace().color(colors.text);
            ui.add(egui::Label::new(text).extend());
        });
    });
    // Over the corner of the frame, and not part of what it lays out.
    let frame = framed.response.rect;
    let spot = Rect::from_min_size(frame.right_top() + Vec2::new(-26.0, 4.0), Vec2::splat(22.0));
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
                Block::Code("fn main() {\n    **not bold**\n}".into()),
                Block::Paragraph(vec![plain("after")]),
            ]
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
