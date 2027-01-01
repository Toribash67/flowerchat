//! Code, with its words coloured by what they are.
//!
//! The language is the word after the three backticks that open the code:
//! its name, or the ending its files have. `syntect` reads the code by the
//! grammars Sublime Text has, of which `two-face` carries those of the
//! languages people write most. A word is then one of the few things
//! [`Kind`] tells apart, and each has a colour made of the palette's own.
//!
//! Code in a language that is not known, and code with none named, is
//! written in one colour, and so is code longer than [`LONGEST`]: reading
//! it takes time, and it is somebody else's to write.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, Context, FontId, Id};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

use crate::theme::{self, CodeColors};

/// The longest code that is coloured, in bytes.
pub const LONGEST: usize = 20_000;
/// How many frames coloured code is kept for after it was last shown.
const KEPT_FOR: u64 = 600;

/// What a stretch of code is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Comment,
    Keyword,
    String,
    Number,
    Name,
}

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// What the grammars call a stretch of code, and what that is to us. The
/// first that fits is taken, so the narrower comes before the wider.
static KINDS: LazyLock<Vec<(Scope, Kind)>> = LazyLock::new(|| {
    [
        ("comment", Kind::Comment),
        ("meta.diff.header", Kind::Comment),
        ("meta.diff.range", Kind::Comment),
        ("markup.deleted", Kind::Comment),
        ("markup.inserted", Kind::Keyword),
        ("markup.heading", Kind::Keyword),
        ("constant.character.escape", Kind::Number),
        ("string", Kind::String),
        ("constant.numeric", Kind::Number),
        ("constant.language", Kind::Number),
        ("constant.character", Kind::Number),
        // `and` and `not` are words of the language. `+` and `=` are left
        // in the colour of text, which most of the code is.
        ("keyword.operator.word", Kind::Keyword),
        ("keyword.operator", Kind::Plain),
        ("keyword", Kind::Keyword),
        ("storage", Kind::Keyword),
        ("entity.name.tag", Kind::Keyword),
        ("entity.name", Kind::Name),
        ("entity.other.attribute-name", Kind::Name),
        ("entity.other.inherited-class", Kind::Name),
        ("support", Kind::Name),
        ("variable.function", Kind::Name),
    ]
    .into_iter()
    .map(|(scope, kind)| (Scope::new(scope).unwrap(), kind))
    .collect()
});

/// Names people give a language that neither it nor its files go by.
///
/// PowerShell has no row because its syntax is not there to point at: it
/// is written with patterns only Oniguruma reads, a C library this app
/// goes without, so its code stays in one colour here.
const ALSO_CALLED: [(&str, &str); 14] = [
    ("shell", "sh"),
    ("zsh", "sh"),
    ("console", "sh"),
    ("c++", "cpp"),
    ("golang", "go"),
    ("rust", "rs"),
    ("python", "py"),
    ("python3", "py"),
    ("javascript", "js"),
    ("typescript", "ts"),
    ("docker", "Dockerfile"),
    ("make", "Makefile"),
    ("jsonc", "json"),
    ("tex", "latex"),
];

fn syntax(language: &str) -> Option<&'static SyntaxReference> {
    // The word may have more after it, as in `rust,ignore`.
    let word = language
        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .find(|word| !word.is_empty())?
        .trim_start_matches('.')
        .to_lowercase();
    let known = ALSO_CALLED
        .iter()
        .find(|(called, _)| *called == word)
        .map_or(word.as_str(), |(_, known)| known);
    SYNTAXES.find_syntax_by_token(known)
}

/// Whether code in `language` is coloured.
pub fn knows(language: &str) -> bool {
    syntax(language).is_some()
}

/// `code` in stretches, each with what it is. The stretches are the whole
/// of the code, in order.
pub fn read<'a>(code: &'a str, language: &str) -> Vec<(&'a str, Kind)> {
    let plain = || vec![(code, Kind::Plain)];
    if code.len() > LONGEST {
        return plain();
    }
    let Some(syntax) = syntax(language) else {
        return plain();
    };
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut read: Vec<(&str, Kind)> = Vec::new();
    for line in code.split_inclusive('\n') {
        // The grammars are written for lines that end.
        let ended;
        let parsed = if line.ends_with('\n') {
            line
        } else {
            ended = format!("{line}\n");
            &ended
        };
        let Ok(changes) = state.parse_line(parsed, &SYNTAXES) else {
            return plain();
        };
        let mut at = 0;
        let mut stretch = |to: usize, stack: &ScopeStack| {
            let to = to.min(line.len());
            if to > at {
                let kind = kind(stack);
                match read.last_mut() {
                    // One stretch for as long as it is the same thing.
                    Some((last, same)) if *same == kind => {
                        let start = last.as_ptr() as usize - code.as_ptr() as usize;
                        let end = line.as_ptr() as usize - code.as_ptr() as usize + to;
                        *last = &code[start..end];
                    }
                    _ => read.push((&line[at..to], kind)),
                }
                at = to;
            }
        };
        for (place, change) in changes {
            stretch(place, &stack);
            if stack.apply(&change).is_err() {
                return plain();
            }
        }
        stretch(line.len(), &stack);
    }
    read
}

/// What the innermost thing the grammar has a name for is.
fn kind(stack: &ScopeStack) -> Kind {
    stack
        .as_slice()
        .iter()
        .rev()
        .find_map(|scope| {
            KINDS
                .iter()
                .find(|(named, _)| named.is_prefix_of(*scope))
                .map(|(_, kind)| *kind)
        })
        .unwrap_or(Kind::Plain)
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    code: String,
    language: String,
    /// The size of the letters, in hundredths of a point.
    size: u32,
    palette: &'static str,
}

#[derive(Default)]
struct Kept {
    jobs: HashMap<Key, (u64, Arc<LayoutJob>)>,
}

/// `code` laid out for drawing, coloured if `language` is one we know. It
/// is read once, and kept for as long as it goes on being shown.
pub fn job(ctx: &Context, code: &str, language: &str, size: f32) -> Arc<LayoutJob> {
    let key = Key {
        code: code.to_owned(),
        language: language.to_owned(),
        size: (size * 100.0).round() as u32,
        palette: theme::palette().id,
    };
    let kept = ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<Mutex<Kept>>>(Id::NULL)
            .clone()
    });
    let mut kept = kept.lock().unwrap();
    let now = ctx.cumulative_frame_nr();
    kept.jobs
        .retain(|_, (shown, _)| now.saturating_sub(*shown) < KEPT_FOR);
    let (shown, job) = kept.jobs.entry(key).or_insert_with(|| {
        let colors = theme::colors();
        (
            now,
            Arc::new(lay_out(code, language, size, colors.text, &colors.code())),
        )
    });
    *shown = now;
    job.clone()
}

fn lay_out(code: &str, language: &str, size: f32, text: Color32, colors: &CodeColors) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (stretch, kind) in read(code, language) {
        let color = match kind {
            Kind::Plain => text,
            Kind::Comment => colors.comment,
            Kind::Keyword => colors.keyword,
            Kind::String => colors.string,
            Kind::Number => colors.number,
            Kind::Name => colors.name,
        };
        job.append(
            stretch,
            0.0,
            TextFormat {
                font_id: FontId::monospace(size),
                color,
                italics: kind == Kind::Comment,
                ..Default::default()
            },
        );
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind_of(code: &str, language: &str, word: &str) -> Kind {
        let read = read(code, language);
        let mut at = 0;
        let place = code.find(word).unwrap();
        for (stretch, kind) in read {
            if place < at + stretch.len() {
                return kind;
            }
            at += stretch.len();
        }
        panic!("{word} is not in the code");
    }

    #[test]
    fn the_words_of_a_language_are_told_apart() {
        let python = "# say it\ndef greet(name):\n    return \"hello \" + name * 2\n";
        assert_eq!(kind_of(python, "python", "# say"), Kind::Comment);
        assert_eq!(kind_of(python, "python", "def"), Kind::Keyword);
        assert_eq!(kind_of(python, "python", "greet"), Kind::Name);
        assert_eq!(kind_of(python, "python", "return"), Kind::Keyword);
        assert_eq!(kind_of(python, "python", "\"hello"), Kind::String);
        assert_eq!(kind_of(python, "python", "2"), Kind::Number);
        assert_eq!(kind_of(python, "python", "+"), Kind::Plain);
        assert_eq!(kind_of(python, "python", "name * 2"), Kind::Plain);

        let rust = "fn main() {\n    let n = 42; // the answer\n}";
        assert_eq!(kind_of(rust, "rust", "fn"), Kind::Keyword);
        assert_eq!(kind_of(rust, "rust", "main"), Kind::Name);
        assert_eq!(kind_of(rust, "rust", "42"), Kind::Number);
        assert_eq!(kind_of(rust, "rust", "// the"), Kind::Comment);
    }

    #[test]
    fn the_stretches_are_the_whole_of_the_code() {
        for (code, language) in [
            ("fn main() {\n    println!(\"hi\");\n}", "rs"),
            ("no line ends this", "py"),
            ("\n\n  \n", "js"),
            ("", "js"),
            ("SELECT * FROM rooms WHERE name = 'lounge';\r\n", "sql"),
            ("å = 'ö' # ü\n", "python"),
            ("whatever this is", "no such language"),
            ("nothing named", ""),
        ] {
            let read = read(code, language);
            let joined: String = read.iter().map(|(stretch, _)| *stretch).collect();
            assert_eq!(joined, code, "{language}");
        }
    }

    #[test]
    fn a_language_is_known_by_its_names_and_its_files() {
        for language in [
            "python",
            "py",
            "Python",
            "rust",
            "rs",
            "rust,ignore",
            "js",
            "javascript",
            "ts",
            "typescript",
            "tsx",
            "c",
            "cpp",
            "c++",
            "h",
            "cs",
            "java",
            "kotlin",
            "swift",
            "go",
            "golang",
            "sh",
            "bash",
            "shell",
            "zsh",
            "json",
            "yaml",
            "yml",
            "toml",
            "sql",
            "html",
            "css",
            "xml",
            "diff",
            "lua",
            "ruby",
            "rb",
            "php",
            "Dockerfile",
            "docker",
            "makefile",
            "latex",
            "tex",
            "haskell",
            "nix",
            "zig",
            "ini",
            "markdown",
            "md",
        ] {
            assert!(knows(language), "{language}");
        }
        for language in ["", "  ", "no-such-language", "text", "plain"] {
            let read = read("if x: pass", language);
            assert_eq!(read, [("if x: pass", Kind::Plain)], "{language}");
        }
    }

    #[test]
    fn code_too_long_to_read_is_left_in_one_colour() {
        let code = "x = 1\n".repeat(LONGEST / 6 + 1);
        assert_eq!(read(&code, "python"), [(code.as_str(), Kind::Plain)]);
    }
}
