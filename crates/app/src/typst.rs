//! Math written the way Typst has it, turned into LaTeX.
//!
//! Some would rather write `sum_(i=1)^n 1/i^2` than
//! `\sum_{i=1}^{n} \frac{1}{i^2}`. Both come between the same dollar
//! signs, so [`looks_like_latex`] tells them apart by what only LaTeX
//! has, and [`to_latex`] turns the rest into LaTeX, which is then typeset
//! like any other formula. A formula as plain as `x^2 + 1` is the same in
//! both, and comes out the same either way.
//!
//! This is what a chat needs of Typst's math, not all of it: letters and
//! numbers, the names of symbols, fractions written with a slash, what is
//! attached with `_` and `^`, text between quotes, and the functions in
//! [`call`]. Nothing here fails. What is not known is passed on as it was
//! written, and the typesetter then either makes something of it or the
//! formula is shown as written. The page does the same, in `app.js`, and
//! `tests/typst-cases.txt` holds both to the same answers.

use std::collections::HashMap;
use std::sync::LazyLock;

/// Typst's names for symbols and their LaTeX: see the file.
static SYMBOLS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    include_str!("../../server/static/typst-symbols.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once(' '))
        .collect()
});

/// Whether math between dollar signs is LaTeX, and not Typst: it has a
/// backslash with something right after it, which in LaTeX starts every
/// command and in Typst only stands before a character to be shown as it
/// is, or it has a brace right after `^` or `_`, which is how LaTeX
/// attaches more than one character and Typst does not.
pub fn looks_like_latex(math: &str) -> bool {
    let mut before = ' ';
    let mut characters = math.chars().peekable();
    while let Some(character) = characters.next() {
        let next = characters.peek().copied();
        match character {
            '\\' if next.is_some_and(|next| !next.is_whitespace() && !"$#\"".contains(next)) => {
                return true;
            }
            '{' if before == '^' || before == '_' => return true,
            _ => {}
        }
        before = character;
    }
    false
}

/// Math written as Typst, as LaTeX.
pub fn to_latex(typst: &str) -> String {
    let mut reader = Reader {
        tokens: tokens(typst),
        at: 0,
        depth: 0,
        lines: false,
    };
    let mut latex = String::new();
    // A bracket that closes nothing is passed on like anything else.
    while reader.at < reader.tokens.len() {
        join(&mut latex, &reader.sequence(&[]));
        if let Some(token) = reader.next() {
            join(&mut latex, &plain(&token));
        }
    }
    let latex = latex.trim();
    // Lines, and places where they are to line up, need something to
    // hold them.
    if reader.lines {
        format!(r"\begin{{aligned}} {latex} \end{{aligned}}")
    } else {
        latex.to_owned()
    }
}

/// Puts `piece` after `latex`, with a space between them where a command
/// would otherwise run on into the letters that follow it.
fn join(latex: &mut String, piece: &str) {
    let letters = latex
        .chars()
        .rev()
        .take_while(char::is_ascii_alphabetic)
        .count();
    let command = letters > 0 && latex[..latex.len() - letters].ends_with('\\');
    if command && piece.starts_with(|first: char| first.is_ascii_alphabetic()) {
        latex.push(' ');
    }
    latex.push_str(piece);
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(String),
    /// A single letter, which is a variable.
    Letter(char),
    /// Letters together, with what follows dots: the name of a symbol or
    /// of a function.
    Name(String),
    /// Text between quotes.
    Text(String),
    /// A character to be shown as it is, which had a backslash before it.
    Shown(char),
    /// A backslash at the end of a line, which ends the line.
    Break,
    Space,
    /// Anything else, as written: a bracket, a sign, an arrow.
    Sign(String),
}

/// Signs of more than one character, the longest first.
const SIGNS: [(&str, &str); 22] = [
    ("<==>", r"\Longleftrightarrow"),
    ("<-->", r"\longleftrightarrow"),
    ("|->", r"\mapsto"),
    ("-->", r"\longrightarrow"),
    ("<--", r"\longleftarrow"),
    ("==>", r"\Longrightarrow"),
    ("<==", r"\Longleftarrow"),
    ("<=>", r"\Leftrightarrow"),
    ("<->", r"\leftrightarrow"),
    ("...", r"\dots"),
    ("->", r"\rightarrow"),
    ("<-", r"\leftarrow"),
    ("=>", r"\Rightarrow"),
    ("!=", r"\neq"),
    ("<=", r"\leq"),
    (">=", r"\geq"),
    ("<<", r"\ll"),
    (">>", r"\gg"),
    (":=", ":="),
    ("||", r"\|"),
    ("~~", r"\approx"),
    ("**", r"\ast\ast"),
];

fn tokens(typst: &str) -> Vec<Token> {
    let characters: Vec<char> = typst.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < characters.len() {
        let character = characters[at];
        let rest = |from: usize| characters[from..].iter();
        if character.is_whitespace() {
            at += rest(at).take_while(|c| c.is_whitespace()).count();
            tokens.push(Token::Space);
        } else if character.is_ascii_digit() {
            let mut length = rest(at).take_while(|c| c.is_ascii_digit()).count();
            // A point belongs to the number if digits follow it.
            if characters.get(at + length) == Some(&'.')
                && characters
                    .get(at + length + 1)
                    .is_some_and(char::is_ascii_digit)
            {
                length += 1;
                length += rest(at + length).take_while(|c| c.is_ascii_digit()).count();
            }
            tokens.push(Token::Number(rest(at).take(length).collect()));
            at += length;
        } else if character.is_alphabetic() {
            let mut length = rest(at).take_while(|c| c.is_alphabetic()).count();
            if length == 1 {
                tokens.push(Token::Letter(character));
            } else {
                // What follows a dot is part of the name if it is a word.
                while characters.get(at + length) == Some(&'.')
                    && characters
                        .get(at + length + 1)
                        .is_some_and(|c| c.is_alphabetic())
                {
                    length += 1;
                    length += rest(at + length).take_while(|c| c.is_alphabetic()).count();
                }
                tokens.push(Token::Name(rest(at).take(length).collect()));
            }
            at += length;
        } else if character == '"' {
            let mut text = String::new();
            at += 1;
            while at < characters.len() && characters[at] != '"' {
                if characters[at] == '\\' && at + 1 < characters.len() {
                    at += 1;
                }
                text.push(characters[at]);
                at += 1;
            }
            at += 1;
            tokens.push(Token::Text(text));
        } else if character == '\\' {
            match characters.get(at + 1) {
                Some(next) if !next.is_whitespace() => {
                    tokens.push(Token::Shown(*next));
                    at += 2;
                }
                _ => {
                    tokens.push(Token::Break);
                    at += 1;
                }
            }
        } else {
            let sign = SIGNS.iter().map(|(sign, _)| *sign).find(|sign| {
                sign.chars()
                    .enumerate()
                    .all(|(place, c)| characters.get(at + place) == Some(&c))
            });
            match sign {
                Some(sign) => {
                    tokens.push(Token::Sign(sign.to_owned()));
                    at += sign.chars().count();
                }
                None => {
                    tokens.push(Token::Sign(character.to_string()));
                    at += 1;
                }
            }
        }
    }
    with_spaces_beside_text(&mut tokens);
    tokens
}

/// Puts the space written between text and what stands beside it into
/// the text. Typst leaves such a space there, as in `1 "if" x > 0`, and
/// LaTeX leaves none unless it is part of the text. Beside a sign there
/// is the room the sign has around it anyway.
fn with_spaces_beside_text(tokens: &mut [Token]) {
    let stands = |token: &Token| {
        matches!(
            token,
            Token::Number(_) | Token::Letter(_) | Token::Name(_) | Token::Shown(_)
        )
    };
    let is_one_of = |token: &Token, signs: &[&str]| matches!(token, Token::Sign(sign) if signs.contains(&sign.as_str()));
    for at in 0..tokens.len() {
        if !matches!(tokens[at], Token::Text(_)) {
            continue;
        }
        // Text before it has taken the space between them already.
        let before = at >= 2
            && tokens[at - 1] == Token::Space
            && (stands(&tokens[at - 2]) || is_one_of(&tokens[at - 2], &[")", "]", "}", "'", "!"]));
        let after = at + 2 < tokens.len()
            && tokens[at + 1] == Token::Space
            && (stands(&tokens[at + 2])
                || matches!(tokens[at + 2], Token::Text(_))
                || is_one_of(&tokens[at + 2], &["(", "[", "{"]));
        if let Token::Text(text) = &mut tokens[at] {
            if before {
                text.insert(0, ' ');
            }
            if after {
                text.push(' ');
            }
        }
    }
}

/// One thing in a formula, as LaTeX.
struct Piece {
    latex: String,
    /// What is between its brackets, if it is nothing but brackets around
    /// something. Under a fraction's bar, and attached to something, the
    /// brackets themselves are left out.
    within: Option<String>,
}

impl Piece {
    fn of(latex: impl Into<String>) -> Self {
        Self {
            latex: latex.into(),
            within: None,
        }
    }

    /// Without the brackets that only held it together.
    fn bare(self) -> String {
        self.within.unwrap_or(self.latex)
    }
}

struct Reader {
    tokens: Vec<Token>,
    at: usize,
    /// How many brackets what is being read is within.
    depth: usize,
    /// Whether the formula has lines of its own, or places where its
    /// lines are to line up, outside every bracket.
    lines: bool,
}

/// How deep brackets are followed. Further in, a bracket is a character
/// like any other: the formula is somebody else's to write, and the
/// typesetter follows none deeper than this either.
const DEEPEST: usize = 32;

impl Reader {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn is_sign(&self, sign: &str) -> bool {
        matches!(self.peek(), Some(Token::Sign(found)) if found == sign)
    }

    fn skip_space(&mut self) {
        while self.peek() == Some(&Token::Space) {
            self.at += 1;
        }
    }

    /// Reads up to one of the signs in `until`, which is left, or to the
    /// end.
    fn sequence(&mut self, until: &[&str]) -> String {
        let mut pieces: Vec<Piece> = Vec::new();
        loop {
            match self.peek() {
                None => break,
                Some(Token::Sign(sign)) if until.contains(&sign.as_str()) => break,
                // A bracket that closes what was not opened here.
                Some(Token::Sign(sign)) if [")", "]", "}"].contains(&sign.as_str()) => break,
                Some(Token::Space) => {
                    self.at += 1;
                    pieces.push(Piece::of(" "));
                }
                Some(Token::Sign(sign)) if sign == "/" => {
                    self.at += 1;
                    while pieces.last().is_some_and(|piece| piece.latex == " ") {
                        pieces.pop();
                    }
                    self.skip_space();
                    let over = pieces.pop();
                    let under = self.term(until);
                    match (over, under) {
                        (Some(over), Some(under)) => pieces.push(Piece::of(format!(
                            r"\frac{{{}}}{{{}}}",
                            over.bare(),
                            under.bare()
                        ))),
                        (over, under) => {
                            pieces.extend(over);
                            pieces.push(Piece::of("/"));
                            pieces.extend(under);
                        }
                    }
                }
                Some(_) => match self.term(until) {
                    Some(piece) => pieces.push(piece),
                    None => break,
                },
            }
        }
        let mut latex = String::new();
        for piece in pieces {
            join(&mut latex, &piece.latex);
        }
        latex
    }

    /// Reads one thing with what is attached to it: `x`, `x_i^2`, `f'`.
    fn term(&mut self, until: &[&str]) -> Option<Piece> {
        let base = self.primary(until)?;
        let (mut primes, mut below, mut above) = (String::new(), None, None);
        loop {
            if self.is_sign("'") {
                self.at += 1;
                primes.push('\'');
            } else if self.is_sign("_") && below.is_none() {
                self.at += 1;
                below = Some(self.attached(until));
            } else if self.is_sign("^") && above.is_none() {
                self.at += 1;
                above = Some(self.attached(until));
            } else {
                break;
            }
        }
        if primes.is_empty() && below.is_none() && above.is_none() {
            return Some(base);
        }
        let mut latex = base.latex + &primes;
        if let Some(below) = below {
            latex.push_str(&format!("_{{{below}}}"));
        }
        if let Some(above) = above {
            latex.push_str(&format!("^{{{above}}}"));
        }
        Some(Piece::of(latex))
    }

    /// Reads what comes after `_` or `^`: one thing, with its sign if it
    /// has one.
    fn attached(&mut self, until: &[&str]) -> String {
        let mut sign = String::new();
        if (self.is_sign("-") || self.is_sign("+"))
            && let Some(Token::Sign(found)) = self.next()
        {
            sign = found;
        }
        sign + &self.primary(until).map(Piece::bare).unwrap_or_default()
    }

    /// Reads one thing: a number, a letter, a name with what it is called
    /// with, text, or brackets with what is in them.
    fn primary(&mut self, until: &[&str]) -> Option<Piece> {
        match self.peek()? {
            Token::Sign(sign)
                if until.contains(&sign.as_str()) || [")", "]", "}"].contains(&sign.as_str()) =>
            {
                None
            }
            _ => Some(match self.next()? {
                Token::Sign(sign) if self.depth >= DEEPEST => Piece::of(plain(&Token::Sign(sign))),
                Token::Name(name) => {
                    if self.is_sign("(")
                        && self.depth < DEEPEST
                        && let Some(called) = self.call(&name)
                    {
                        Piece::of(called)
                    } else {
                        Piece::of(symbol(&name))
                    }
                }
                Token::Sign(sign) if sign == "(" => {
                    self.depth += 1;
                    let within = self.sequence(&[")"]);
                    self.depth -= 1;
                    let closed = self.is_sign(")");
                    self.at += usize::from(closed);
                    Piece {
                        latex: around("(", &within, if closed { ")" } else { "" }),
                        within: closed.then_some(within),
                    }
                }
                Token::Sign(sign) if sign == "[" || sign == "{" => {
                    let close = if sign == "[" { "]" } else { "}" };
                    self.depth += 1;
                    let within = self.sequence(&[close]);
                    self.depth -= 1;
                    let closed = self.is_sign(close);
                    self.at += usize::from(closed);
                    Piece::of(around(&sign, &within, if closed { close } else { "" }))
                }
                token => {
                    let ends_or_lines_up =
                        token == Token::Break || token == Token::Sign("&".into());
                    self.lines |= ends_or_lines_up && self.depth == 0;
                    Piece::of(plain(&token))
                }
            }),
        }
    }

    /// Reads what the function `name` is called with, and gives the call
    /// as LaTeX. `None`, with nothing read, if it is no function we know.
    fn call(&mut self, name: &str) -> Option<String> {
        if !FUNCTIONS.contains(&name) {
            return None;
        }
        self.at += 1;
        self.depth += 1;
        // What it is called with, in rows where semicolons part them, and
        // what was given by name, such as `delim: "["`.
        let mut rows: Vec<Vec<String>> = vec![Vec::new()];
        let mut named: HashMap<String, String> = HashMap::new();
        loop {
            self.skip_space();
            if let Some((key, value)) = self.named() {
                named.insert(key, value);
            } else {
                let given = self.sequence(&[",", ";", ")"]);
                if !given.trim().is_empty() || self.is_sign(",") || self.is_sign(";") {
                    rows.last_mut().unwrap().push(given.trim().to_owned());
                }
            }
            match self.next() {
                Some(Token::Sign(sign)) if sign == "," => {}
                Some(Token::Sign(sign)) if sign == ";" => rows.push(Vec::new()),
                _ => break,
            }
        }
        self.depth -= 1;
        if rows.last().is_some_and(Vec::is_empty) && rows.len() > 1 {
            rows.pop();
        }
        Some(call(name, &rows, &named))
    }

    /// Reads `name: value`, if that is what comes.
    fn named(&mut self) -> Option<(String, String)> {
        let Some(Token::Name(name)) = self.peek().cloned() else {
            return None;
        };
        if !matches!(self.tokens.get(self.at + 1), Some(Token::Sign(sign)) if sign == ":") {
            return None;
        }
        self.at += 2;
        self.skip_space();
        let value = match self.peek() {
            // As it was written: it is a name for something, not math.
            Some(Token::Text(text)) => {
                let text = text.clone();
                self.at += 1;
                text
            }
            _ => self.sequence(&[",", ";", ")"]).trim().to_owned(),
        };
        Some((name, value))
    }
}

/// A token that is nothing more than itself, as LaTeX.
fn plain(token: &Token) -> String {
    match token {
        Token::Number(number) => number.clone(),
        Token::Letter(letter) => letter.to_string(),
        Token::Name(name) => symbol(name),
        Token::Text(text) => format!(r"\text{{{}}}", shown(text)),
        Token::Shown(character) => shown(&character.to_string()),
        // With braces after it, so that a bracket that follows is not
        // taken for how much room to leave.
        Token::Break => r"\\{}".to_owned(),
        Token::Space => " ".to_owned(),
        Token::Sign(sign) => match SIGNS.iter().find(|(known, _)| known == sign) {
            Some((_, latex)) => (*latex).to_owned(),
            None => match sign.as_str() {
                "*" => r"\ast".to_owned(),
                "{" | "}" | "%" | "#" => format!(r"\{sign}"),
                _ => sign.clone(),
            },
        },
    }
}

/// Text with the characters LaTeX reads as something else written out.
fn shown(text: &str) -> String {
    let mut shown = String::new();
    for character in text.chars() {
        match character {
            '\\' => shown.push_str(r"\backslash "),
            '^' => shown.push_str(r"\hat{}"),
            '~' => shown.push_str(r"\sim "),
            '{' | '}' | '$' | '&' | '#' | '%' | '_' => {
                shown.push('\\');
                shown.push(character);
            }
            _ => shown.push(character),
        }
    }
    shown
}

/// The symbol Typst calls `name`, as LaTeX. A name that is none is passed
/// on as its letters: `mc` in `E = mc^2` is m times c to whoever wrote it.
fn symbol(name: &str) -> String {
    let mut known = name;
    loop {
        if let Some(latex) = SYMBOLS.get(known) {
            return (*latex).to_owned();
        }
        let letters: Vec<char> = known.chars().collect();
        if let [first, second] = letters[..]
            && first == second
            && first.is_ascii_uppercase()
        {
            return format!(r"\mathbb{{{first}}}");
        }
        // As the name it is without what follows its last dot.
        match known.rsplit_once('.') {
            Some((shorter, _)) => known = shorter,
            None => return name.to_owned(),
        }
    }
}

/// `within` between brackets. They grow with what they hold where that is
/// taller than a line, as they do in Typst.
fn around(open: &str, within: &str, close: &str) -> String {
    let brace = |bracket: &str| match bracket {
        "{" | "}" => format!(r"\{bracket}"),
        _ => bracket.to_owned(),
    };
    let tall = [r"\frac", r"\binom", r"\begin", r"\sum", r"\prod", r"\int"]
        .iter()
        .any(|tall| within.contains(tall));
    if tall && !close.is_empty() {
        format!(r"\left{} {within} \right{}", brace(open), brace(close))
    } else {
        format!("{}{within}{}", brace(open), brace(close))
    }
}

/// The functions of Typst's math that are known here.
const FUNCTIONS: [&str; 46] = [
    "frac",
    "binom",
    "sqrt",
    "root",
    "vec",
    "mat",
    "cases",
    "abs",
    "norm",
    "floor",
    "ceil",
    "round",
    "lr",
    "bold",
    "italic",
    "upright",
    "bb",
    "cal",
    "frak",
    "mono",
    "sans",
    "serif",
    "text",
    "op",
    "hat",
    "tilde",
    "macron",
    "overline",
    "underline",
    "dot",
    "ddot",
    "arrow",
    "acute",
    "grave",
    "breve",
    "caron",
    "circle",
    "overbrace",
    "underbrace",
    "cancel",
    "limits",
    "scripts",
    "display",
    "inline",
    "script",
    "sscript",
];

/// A call of one of [`FUNCTIONS`], as LaTeX. `rows` is what it was called
/// with, and `named` what was given by name.
fn call(name: &str, rows: &[Vec<String>], named: &HashMap<String, String>) -> String {
    let given: Vec<&str> = rows.iter().flatten().map(String::as_str).collect();
    let first = given.first().copied().unwrap_or_default();
    let second = given.get(1).copied().unwrap_or_default();
    let all = given.join(", ");
    let wrap = |command: &str| format!(r"\{command}{{{all}}}");
    let between = |open: &str, close: &str| format!(r"\left{open} {all} \right{close}");
    // A matrix, in the brackets asked for: round ones if none were.
    let matrix = |rows: Vec<String>| {
        let kind = match named.get("delim").map(String::as_str) {
            None | Some("(") => "pmatrix",
            Some("[") => "bmatrix",
            Some("{") => "Bmatrix",
            Some("|") => "vmatrix",
            Some("||") => "Vmatrix",
            Some(_) => "matrix",
        };
        format!(r"\begin{{{kind}}} {} \end{{{kind}}}", rows.join(r" \\ "))
    };
    match name {
        "frac" => format!(r"\frac{{{first}}}{{{second}}}"),
        "binom" => format!(r"\binom{{{first}}}{{{second}}}"),
        "sqrt" => wrap("sqrt"),
        "root" => format!(r"\sqrt[{first}]{{{second}}}"),
        "vec" => matrix(given.iter().map(|row| (*row).to_owned()).collect()),
        "mat" => matrix(rows.iter().map(|row| row.join(" & ")).collect()),
        "cases" => format!(r"\begin{{cases}} {} \end{{cases}}", given.join(r" \\ ")),
        "abs" => between("|", "|"),
        "norm" => between(r"\|", r"\|"),
        "floor" => between(r"\lfloor", r"\rfloor"),
        "ceil" => between(r"\lceil", r"\rceil"),
        "round" => between(r"\lfloor", r"\rceil"),
        "bold" => wrap("boldsymbol"),
        "italic" => wrap("mathit"),
        "upright" | "serif" => wrap("mathrm"),
        "bb" => wrap("mathbb"),
        "cal" => wrap("mathcal"),
        "frak" => wrap("mathfrak"),
        "mono" => wrap("mathtt"),
        "sans" => wrap("mathsf"),
        // Text given to these two is `\text{…}` by now.
        "text" => all,
        "op" => format!(
            r"\operatorname{{{}}}",
            all.trim_start_matches(r"\text{").trim_end_matches('}')
        ),
        "hat" => wrap("hat"),
        "tilde" => wrap("tilde"),
        "macron" => wrap("bar"),
        "overline" => wrap("overline"),
        "underline" => wrap("underline"),
        "dot" => wrap("dot"),
        "ddot" => wrap("ddot"),
        "arrow" => wrap("vec"),
        "acute" => wrap("acute"),
        "grave" => wrap("grave"),
        "breve" => wrap("breve"),
        "caron" => wrap("check"),
        "circle" => wrap("mathring"),
        "cancel" => wrap("cancel"),
        // What is written over or under the brace comes second.
        "overbrace" if given.len() > 1 => format!(r"\overbrace{{{first}}}^{{{second}}}"),
        "underbrace" if given.len() > 1 => format!(r"\underbrace{{{first}}}_{{{second}}}"),
        "overbrace" => wrap("overbrace"),
        "underbrace" => wrap("underbrace"),
        "limits" => format!(r"\mathop{{{all}}}\limits"),
        "display" => format!(r"{{\displaystyle {all}}}"),
        "inline" => format!(r"{{\textstyle {all}}}"),
        "script" => format!(r"{{\scriptstyle {all}}}"),
        "sscript" => format!(r"{{\scriptscriptstyle {all}}}"),
        // `lr` and `scripts` change nothing that is shown here.
        _ => all,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is written in `tests/typst-cases.txt`: a formula as Typst,
    /// and under it, set in, the LaTeX it becomes.
    fn cases() -> Vec<(&'static str, &'static str)> {
        let written = include_str!("../tests/typst-cases.txt");
        let mut cases = Vec::new();
        let mut lines = written.lines().filter(|line| !line.starts_with('#'));
        while let Some(typst) = lines.next() {
            if typst.trim().is_empty() {
                continue;
            }
            let latex = lines.next().expect("the LaTeX for the last formula");
            assert!(latex.starts_with("    "), "{typst} has no LaTeX under it");
            cases.push((typst, latex.trim()));
        }
        cases
    }

    #[test]
    fn typst_becomes_the_latex_written_for_it() {
        let cases = cases();
        assert!(cases.len() > 40);
        let wrong: Vec<String> = cases
            .iter()
            .filter(|(typst, latex)| to_latex(typst) != *latex)
            .map(|(typst, latex)| {
                format!(
                    "{typst}\n    became {}\n    not    {latex}",
                    to_latex(typst)
                )
            })
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn what_typst_becomes_can_be_typeset() {
        let typeset =
            |latex: &str| crate::math::picture(latex, true, 20.0, egui::Color32::WHITE).is_ok();
        for (typst, _) in cases() {
            assert!(typeset(&to_latex(typst)), "{typst}: {}", to_latex(typst));
        }
        // Every symbol, by the name Typst has for it.
        for name in SYMBOLS.keys() {
            assert!(typeset(&to_latex(&format!("a {name} b"))), "{name}");
        }
    }

    #[test]
    fn latex_is_told_from_typst() {
        for latex in [
            r"\frac{1}{2}",
            r"x \in A",
            r"\alpha",
            "x^{10}",
            "a_{ij}",
            r"\{x\}",
            r"a \\ b",
            r"a\,b",
        ] {
            assert!(looks_like_latex(latex), "{latex}");
        }
        for typst in [
            "x^2 + y^2",
            "sum_(i=1)^n i",
            "{x in A | x > 0}",
            "alpha + beta",
            "a \\\nb",
            "a \\ b",
            r#""a \" b""#,
            "E = mc^2",
            "1/2",
            "",
        ] {
            assert!(!looks_like_latex(typst), "{typst}");
        }
    }

    #[test]
    fn nothing_written_makes_it_fail() {
        for typst in [
            "",
            " ",
            "(",
            ")",
            "((a",
            "a))",
            "a/",
            "/b",
            "/",
            "^",
            "_",
            "a^",
            "a_^",
            "frac(",
            "frac()",
            "frac(a",
            "mat(;;)",
            "mat(1, 2; 3",
            "vec(,)",
            "\"unclosed",
            "\\",
            "a.b.c",
            "sqrt",
            "delim: 3",
            "x''''",
            "]}[{",
            "å + ö · 你好",
            &"(".repeat(2000),
            &"a/".repeat(2000),
            &"x^".repeat(2000),
        ] {
            let _ = to_latex(typst);
        }
    }
}
