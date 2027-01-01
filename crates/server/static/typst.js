// Math written the way Typst has it, turned into LaTeX.
//
// Some would rather write `sum_(i=1)^n 1/i^2` than
// `\sum_{i=1}^{n} \frac{1}{i^2}`. Both come between the same dollar signs,
// so `looksLikeLatex` tells them apart by what only LaTeX has, and
// `toLatex` turns the rest into LaTeX, which KaTeX then draws like any
// other formula.
//
// This is the app's `crates/app/src/typst.rs` over again, step for step,
// so that a formula reads the same in both. Change one and change the
// other: `crates/app/tests/typst-cases.txt` holds both to the same
// answers, and `typst-symbols.txt` is the one table of names they share.
//
// Nothing here fails. What is not known is passed on as it was written.

'use strict';

const typst = (() => {
  const isSpace = (char) => char !== undefined && /^\p{White_Space}$/u.test(char);
  const isLetter = (char) => char !== undefined && /^\p{Alphabetic}$/u.test(char);
  const isDigit = (char) => char !== undefined && char >= '0' && char <= '9';
  const trim = (text) => text.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '');

  /**
   * Whether math between dollar signs is LaTeX, and not Typst: it has a
   * backslash with something right after it, which in LaTeX starts every
   * command and in Typst only stands before a character to be shown as it
   * is, or it has a brace right after `^` or `_`.
   */
  function looksLikeLatex(math) {
    const chars = Array.from(math);
    for (let at = 0; at < chars.length; at++) {
      const next = chars[at + 1];
      if (chars[at] === '\\' && next !== undefined && !isSpace(next) && !'$#"'.includes(next)) return true;
      if (chars[at] === '{' && (chars[at - 1] === '^' || chars[at - 1] === '_')) return true;
    }
    return false;
  }

  /** The table in `typst-symbols.txt`: a name, a space, and its LaTeX. */
  function readSymbols(written) {
    const symbols = new Map();
    for (const line of written.split(/\r?\n/)) {
      const space = line.indexOf(' ');
      if (!line.startsWith('#') && space !== -1) symbols.set(line.slice(0, space), line.slice(space + 1));
    }
    return symbols;
  }

  /**
   * Puts `piece` after `latex`, with a space between them where a command
   * would otherwise run on into the letters that follow it.
   */
  const join = (latex, piece) => (/\\[A-Za-z]+$/.test(latex) && /^[A-Za-z]/.test(piece) ? `${latex} ${piece}` : latex + piece);

  /** Signs of more than one character, the longest first. */
  const SIGNS = [
    ['<==>', '\\Longleftrightarrow'],
    ['<-->', '\\longleftrightarrow'],
    ['|->', '\\mapsto'],
    ['-->', '\\longrightarrow'],
    ['<--', '\\longleftarrow'],
    ['==>', '\\Longrightarrow'],
    ['<==', '\\Longleftarrow'],
    ['<=>', '\\Leftrightarrow'],
    ['<->', '\\leftrightarrow'],
    ['...', '\\dots'],
    ['->', '\\rightarrow'],
    ['<-', '\\leftarrow'],
    ['=>', '\\Rightarrow'],
    ['!=', '\\neq'],
    ['<=', '\\leq'],
    ['>=', '\\geq'],
    ['<<', '\\ll'],
    ['>>', '\\gg'],
    [':=', ':='],
    ['||', '\\|'],
    ['~~', '\\approx'],
    ['**', '\\ast\\ast'],
  ];

  // A token is `{ kind, value }`. The kinds: a number; a letter, which
  // is a variable; a name, which is letters together with what follows
  // dots; text between quotes; shown, a character that had a backslash
  // before it; break, a backslash at the end of a line; space; and sign,
  // which is anything else as written.
  function tokens(written) {
    const chars = Array.from(written);
    const found = [];
    let at = 0;
    const run = (from, test) => {
      let length = 0;
      while (from + length < chars.length && test(chars[from + length])) length++;
      return length;
    };
    while (at < chars.length) {
      const char = chars[at];
      if (isSpace(char)) {
        at += run(at, isSpace);
        found.push({ kind: 'space' });
      } else if (isDigit(char)) {
        let length = run(at, isDigit);
        // A point belongs to the number if digits follow it.
        if (chars[at + length] === '.' && isDigit(chars[at + length + 1])) {
          length += 1;
          length += run(at + length, isDigit);
        }
        found.push({ kind: 'number', value: chars.slice(at, at + length).join('') });
        at += length;
      } else if (isLetter(char)) {
        let length = run(at, isLetter);
        if (length === 1) {
          found.push({ kind: 'letter', value: char });
        } else {
          // What follows a dot is part of the name if it is a word.
          while (chars[at + length] === '.' && isLetter(chars[at + length + 1])) {
            length += 1;
            length += run(at + length, isLetter);
          }
          found.push({ kind: 'name', value: chars.slice(at, at + length).join('') });
        }
        at += length;
      } else if (char === '"') {
        let text = '';
        at += 1;
        while (at < chars.length && chars[at] !== '"') {
          if (chars[at] === '\\' && at + 1 < chars.length) at += 1;
          text += chars[at];
          at += 1;
        }
        at += 1;
        found.push({ kind: 'text', value: text });
      } else if (char === '\\') {
        const next = chars[at + 1];
        if (next !== undefined && !isSpace(next)) {
          found.push({ kind: 'shown', value: next });
          at += 2;
        } else {
          found.push({ kind: 'break' });
          at += 1;
        }
      } else {
        const sign = SIGNS.map(([known]) => known).find((known) => Array.from(known).every((c, place) => chars[at + place] === c));
        found.push({ kind: 'sign', value: sign || char });
        at += sign ? sign.length : 1;
      }
    }
    // The space written between text and what stands beside it goes into
    // the text. Typst leaves such a space there, as in `1 "if" x > 0`,
    // and LaTeX leaves none unless it is part of the text. Beside a sign
    // there is the room the sign has around it anyway.
    const stands = (token) => ['number', 'letter', 'name', 'shown'].includes(token.kind);
    const isOneOf = (token, signs) => token.kind === 'sign' && signs.includes(token.value);
    found.forEach((token, place) => {
      if (token.kind !== 'text') return;
      const [twoBefore, before, after, twoAfter] = [found[place - 2], found[place - 1], found[place + 1], found[place + 2]];
      // Text before it has taken the space between them already.
      const leads = twoBefore && before.kind === 'space' && (stands(twoBefore) || isOneOf(twoBefore, [')', ']', '}', "'", '!']));
      const trails = twoAfter && after.kind === 'space' && (stands(twoAfter) || twoAfter.kind === 'text' || isOneOf(twoAfter, ['(', '[', '{']));
      token.value = `${leads ? ' ' : ''}${token.value}${trails ? ' ' : ''}`;
    });
    return found;
  }

  /** Text with the characters LaTeX reads as something else written out. */
  function shown(text) {
    let made = '';
    for (const char of text) {
      if (char === '\\') made += '\\backslash ';
      else if (char === '^') made += '\\hat{}';
      else if (char === '~') made += '\\sim ';
      else if ('{}$&#%_'.includes(char)) made += `\\${char}`;
      else made += char;
    }
    return made;
  }

  /**
   * `within` between brackets. They grow with what they hold where that
   * is taller than a line, as they do in Typst.
   */
  function around(open, within, close) {
    const brace = (bracket) => (bracket === '{' || bracket === '}' ? `\\${bracket}` : bracket);
    const tall = ['\\frac', '\\binom', '\\begin', '\\sum', '\\prod', '\\int'].some((tall) => within.includes(tall));
    return tall && close ? `\\left${brace(open)} ${within} \\right${brace(close)}` : `${brace(open)}${within}${brace(close)}`;
  }

  /** The functions of Typst's math that are known here. */
  const FUNCTIONS = new Set([
    'frac', 'binom', 'sqrt', 'root', 'vec', 'mat', 'cases', 'abs', 'norm', 'floor', 'ceil', 'round', 'lr',
    'bold', 'italic', 'upright', 'bb', 'cal', 'frak', 'mono', 'sans', 'serif', 'text', 'op',
    'hat', 'tilde', 'macron', 'overline', 'underline', 'dot', 'ddot', 'arrow', 'acute', 'grave', 'breve', 'caron', 'circle',
    'overbrace', 'underbrace', 'cancel', 'limits', 'scripts', 'display', 'inline', 'script', 'sscript',
  ]);

  /** The commands of LaTeX that take what one of `FUNCTIONS` is called with, whole. */
  const WRAPS = {
    sqrt: 'sqrt', bold: 'boldsymbol', italic: 'mathit', upright: 'mathrm', serif: 'mathrm', bb: 'mathbb', cal: 'mathcal',
    frak: 'mathfrak', mono: 'mathtt', sans: 'mathsf', hat: 'hat', tilde: 'tilde', macron: 'bar', overline: 'overline',
    underline: 'underline', dot: 'dot', ddot: 'ddot', arrow: 'vec', acute: 'acute', grave: 'grave', breve: 'breve',
    caron: 'check', circle: 'mathring', cancel: 'cancel', overbrace: 'overbrace', underbrace: 'underbrace',
  };

  /** The brackets of LaTeX that one of `FUNCTIONS` puts what it is called with between. */
  const BETWEEN = {
    abs: ['|', '|'],
    norm: ['\\|', '\\|'],
    floor: ['\\lfloor', '\\rfloor'],
    ceil: ['\\lceil', '\\rceil'],
    round: ['\\lfloor', '\\rceil'],
  };

  const MATRICES = { '(': 'pmatrix', '[': 'bmatrix', '{': 'Bmatrix', '|': 'vmatrix', '||': 'Vmatrix' };

  /**
   * A call of one of `FUNCTIONS`, as LaTeX. `rows` is what it was called
   * with, and `named` what was given by name.
   */
  function call(name, rows, named) {
    const given = rows.flat();
    const first = given[0] || '';
    const second = given[1] || '';
    const all = given.join(', ');
    // A matrix, in the brackets asked for: round ones if none were.
    const matrix = (lines) => {
      const delim = named.has('delim') ? named.get('delim') : '(';
      const kind = Object.hasOwn(MATRICES, delim) ? MATRICES[delim] : 'matrix';
      return `\\begin{${kind}} ${lines.join(' \\\\ ')} \\end{${kind}}`;
    };
    switch (name) {
      case 'frac': return `\\frac{${first}}{${second}}`;
      case 'binom': return `\\binom{${first}}{${second}}`;
      case 'root': return `\\sqrt[${first}]{${second}}`;
      case 'vec': return matrix(given);
      case 'mat': return matrix(rows.map((row) => row.join(' & ')));
      case 'cases': return `\\begin{cases} ${given.join(' \\\\ ')} \\end{cases}`;
      // Text given to this one is `\text{…}` by now.
      case 'op': return `\\operatorname{${all.replace(/^(?:\\text\{)+/, '').replace(/\}+$/, '')}}`;
      case 'limits': return `\\mathop{${all}}\\limits`;
      case 'display': return `{\\displaystyle ${all}}`;
      case 'inline': return `{\\textstyle ${all}}`;
      case 'script': return `{\\scriptstyle ${all}}`;
      case 'sscript': return `{\\scriptscriptstyle ${all}}`;
      default:
    }
    // What is written over or under the brace comes second.
    if (name === 'overbrace' && given.length > 1) return `\\overbrace{${first}}^{${second}}`;
    if (name === 'underbrace' && given.length > 1) return `\\underbrace{${first}}_{${second}}`;
    if (Object.hasOwn(BETWEEN, name)) return `\\left${BETWEEN[name][0]} ${all} \\right${BETWEEN[name][1]}`;
    if (Object.hasOwn(WRAPS, name)) return `\\${WRAPS[name]}{${all}}`;
    // `text`, `lr` and `scripts` change nothing that is shown here.
    return all;
  }

  /**
   * How deep brackets are followed. Further in, a bracket is a character
   * like any other: the formula is somebody else's to write, and KaTeX
   * is held to a size as well.
   */
  const DEEPEST = 32;

  const CLOSING = [')', ']', '}'];

  /** Math written as Typst, as LaTeX. `symbols` is what `readSymbols` gave. */
  function toLatex(written, symbols) {
    const all = tokens(written);
    let at = 0;
    // How many brackets what is being read is within.
    let depth = 0;
    // Whether the formula has lines of its own, or places where its lines
    // are to line up, outside every bracket.
    let lines = false;

    const peek = () => all[at];
    const next = () => all[at++];
    const isSign = (sign) => at < all.length && all[at].kind === 'sign' && all[at].value === sign;
    const skipSpace = () => {
      while (at < all.length && all[at].kind === 'space') at++;
    };

    // The symbol Typst calls `name`. A name that is none is passed on as
    // its letters: `mc` in `E = mc^2` is m times c to whoever wrote it.
    const symbol = (name) => {
      let known = name;
      for (;;) {
        if (symbols.has(known)) return symbols.get(known);
        const letters = Array.from(known);
        if (letters.length === 2 && letters[0] === letters[1] && letters[0] >= 'A' && letters[0] <= 'Z') return `\\mathbb{${letters[0]}}`;
        // As the name it is without what follows its last dot.
        const dot = known.lastIndexOf('.');
        if (dot === -1) return name;
        known = known.slice(0, dot);
      }
    };

    // A token that is nothing more than itself.
    const plain = (token) => {
      switch (token.kind) {
        case 'number': return token.value;
        case 'letter': return token.value;
        case 'name': return symbol(token.value);
        case 'text': return `\\text{${shown(token.value)}}`;
        case 'shown': return shown(token.value);
        // With braces after it, so that a bracket that follows is not
        // taken for how much room to leave.
        case 'break': return '\\\\{}';
        case 'space': return ' ';
        default: {
          const sign = SIGNS.find(([known]) => known === token.value);
          if (sign) return sign[1];
          if (token.value === '*') return '\\ast';
          return '{}%#'.includes(token.value) ? `\\${token.value}` : token.value;
        }
      }
    };

    // A piece is `{ latex, within }`: one thing in the formula, and what
    // is between its brackets if it is nothing but brackets around
    // something. Under a fraction's bar, and attached to something, the
    // brackets themselves are left out.
    const piece = (latex) => ({ latex, within: null });
    const bare = (made) => (made.within === null ? made.latex : made.within);

    // Reads `name: value`, if that is what comes.
    const namedValue = () => {
      const name = peek();
      const colon = all[at + 1];
      if (!name || name.kind !== 'name' || !colon || colon.kind !== 'sign' || colon.value !== ':') return null;
      at += 2;
      skipSpace();
      // Text is taken as it was written: it is a name for something,
      // not math.
      if (peek() && peek().kind === 'text') return [name.value, next().value];
      return [name.value, trim(sequence([',', ';', ')']))];
    };

    // Reads what the function `name` is called with, and gives the call
    // as LaTeX.
    const called = (name) => {
      at += 1;
      depth += 1;
      // What it is called with, in rows where semicolons part them, and
      // what was given by name, such as `delim: "["`.
      const rows = [[]];
      const named = new Map();
      for (;;) {
        skipSpace();
        const pair = namedValue();
        if (pair) {
          named.set(pair[0], pair[1]);
        } else {
          const given = sequence([',', ';', ')']);
          if (trim(given) || isSign(',') || isSign(';')) rows[rows.length - 1].push(trim(given));
        }
        const after = next();
        if (after && after.kind === 'sign' && after.value === ',') continue;
        if (after && after.kind === 'sign' && after.value === ';') rows.push([]);
        else break;
      }
      depth -= 1;
      if (rows.length > 1 && !rows[rows.length - 1].length) rows.pop();
      return call(name, rows, named);
    };

    // Reads one thing: a number, a letter, a name with what it is called
    // with, text, or brackets with what is in them.
    const primary = (until) => {
      const ahead = peek();
      if (!ahead) return null;
      if (ahead.kind === 'sign' && (until.includes(ahead.value) || CLOSING.includes(ahead.value))) return null;
      const token = next();
      if (token.kind === 'sign' && depth >= DEEPEST) return piece(plain(token));
      if (token.kind === 'name') {
        const known = isSign('(') && depth < DEEPEST && FUNCTIONS.has(token.value);
        return piece(known ? called(token.value) : symbol(token.value));
      }
      if (token.kind === 'sign' && '([{'.includes(token.value)) {
        const close = { '(': ')', '[': ']', '{': '}' }[token.value];
        depth += 1;
        const within = sequence([close]);
        depth -= 1;
        const closed = isSign(close);
        if (closed) at += 1;
        const latex = around(token.value, within, closed ? close : '');
        // Only round brackets are there to hold something together.
        return { latex, within: closed && token.value === '(' ? within : null };
      }
      const endsOrLinesUp = token.kind === 'break' || (token.kind === 'sign' && token.value === '&');
      if (endsOrLinesUp && depth === 0) lines = true;
      return piece(plain(token));
    };

    // Reads what comes after `_` or `^`: one thing, with its sign if it
    // has one.
    const attached = (until) => {
      const sign = isSign('-') || isSign('+') ? next().value : '';
      const made = primary(until);
      return sign + (made ? bare(made) : '');
    };

    // Reads one thing with what is attached to it: `x`, `x_i^2`, `f'`.
    const term = (until) => {
      const base = primary(until);
      if (!base) return null;
      let primes = '';
      let below = null;
      let above = null;
      for (;;) {
        if (isSign("'")) {
          at += 1;
          primes += "'";
        } else if (isSign('_') && below === null) {
          at += 1;
          below = attached(until);
        } else if (isSign('^') && above === null) {
          at += 1;
          above = attached(until);
        } else {
          break;
        }
      }
      if (!primes && below === null && above === null) return base;
      let latex = base.latex + primes;
      if (below !== null) latex += `_{${below}}`;
      if (above !== null) latex += `^{${above}}`;
      return piece(latex);
    };

    // Reads up to one of the signs in `until`, which is left, or to the
    // end.
    function sequence(until) {
      const pieces = [];
      for (;;) {
        const ahead = peek();
        if (!ahead) break;
        // The second is a bracket that closes what was not opened here.
        if (ahead.kind === 'sign' && (until.includes(ahead.value) || CLOSING.includes(ahead.value))) break;
        if (ahead.kind === 'space') {
          at += 1;
          pieces.push(piece(' '));
        } else if (ahead.kind === 'sign' && ahead.value === '/') {
          at += 1;
          while (pieces.length && pieces[pieces.length - 1].latex === ' ') pieces.pop();
          skipSpace();
          const over = pieces.pop();
          const under = term(until);
          if (over && under) {
            pieces.push(piece(`\\frac{${bare(over)}}{${bare(under)}}`));
          } else {
            if (over) pieces.push(over);
            pieces.push(piece('/'));
            if (under) pieces.push(under);
          }
        } else {
          const made = term(until);
          if (!made) break;
          pieces.push(made);
        }
      }
      return pieces.reduce((latex, made) => join(latex, made.latex), '');
    }

    let latex = '';
    // A bracket that closes nothing is passed on like anything else.
    while (at < all.length) {
      latex = join(latex, sequence([]));
      const token = next();
      if (token) latex = join(latex, plain(token));
    }
    latex = trim(latex);
    // Lines, and places where they are to line up, need something to
    // hold them.
    return lines ? `\\begin{aligned} ${latex} \\end{aligned}` : latex;
  }

  return { looksLikeLatex, readSymbols, toLatex };
})();
