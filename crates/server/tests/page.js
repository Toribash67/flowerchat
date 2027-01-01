// Holds the page's reader of Typst to the cases the app's is held to, and
// asks KaTeX to typeset what it makes of each, and of every symbol by the
// name Typst has for it. What happens in a room is held to be told as the
// app tells it. Run by `page.rs`, with the folder of the page's
// files and the file of cases.

'use strict';

const fs = require('fs');
const path = require('path');
const vm = require('vm');

const [files, cases] = process.argv.slice(2);
// The reader is a script for a page, and leaves `typst` behind.
const typst = vm.runInNewContext(`${fs.readFileSync(path.join(files, 'typst.js'), 'utf8')}\n;typst`);
const symbols = typst.readSymbols(fs.readFileSync(path.join(files, 'typst-symbols.txt'), 'utf8'));
// Whichever version of KaTeX the page has.
const vendored = path.join(files, 'vendor');
const katex = require(path.join(vendored, fs.readdirSync(vendored).find((name) => name.startsWith('katex-')), 'katex.min.js'));

const wrong = [];
/** Asks KaTeX for `latex` the way the page does. */
const typeset = (written, latex) => {
  try {
    katex.renderToString(latex, { displayMode: true, throwOnError: true, trust: false, strict: 'ignore', maxSize: 50, maxExpand: 500 });
  } catch (error) {
    wrong.push(`${written}\n    became ${latex}\n    which KaTeX does not typeset: ${error.message}`);
  }
};

const lines = fs.readFileSync(cases, 'utf8').split('\n').filter((line) => !line.startsWith('#'));
let read = 0;
for (let at = 0; at < lines.length; at++) {
  if (!lines[at].trim()) continue;
  const written = lines[at];
  const latex = (lines[++at] || '').trim();
  const made = typst.toLatex(written, symbols);
  if (made !== latex) wrong.push(`${written}\n    became ${made}\n    not    ${latex}`);
  typeset(written, made);
  read++;
}
if (read <= 40) wrong.push(`only ${read} cases were read`);
for (const name of symbols.keys()) typeset(name, typst.toLatex(`a ${name} b`, symbols));

// LaTeX is told from Typst as in the app.
for (const latex of ['\\frac{1}{2}', 'x \\in A', '\\alpha', 'x^{10}', 'a_{ij}', '\\{x\\}', 'a \\\\ b', 'a\\,b']) {
  if (!typst.looksLikeLatex(latex)) wrong.push(`${latex} was taken for Typst`);
}
for (const written of ['x^2 + y^2', 'sum_(i=1)^n i', '{x in A | x > 0}', 'alpha + beta', 'a \\\nb', 'a \\ b', '"a \\" b"', 'E = mc^2', '1/2', '']) {
  if (typst.looksLikeLatex(written)) wrong.push(`${written} was taken for LaTeX`);
}

// What happens in the room is told as in the app: these are the cases of
// its timeline.rs.
const app = fs.readFileSync(path.join(files, 'app.js'), 'utf8');
const source = (name) => app.match(new RegExp(`^function ${name}\\([\\s\\S]*?^}`, 'm'))[0];
const { told, holds } = vm.runInNewContext(`const HOLDS_FOR = 5;\n${['names', 'told', 'holds'].map(source).join('\n')}\n({ told, holds })`);
const joined = (...names) => ({ room: 'lounge', with: names });
const someone = (what) => (who) => ({ who, what });
const [arrived, connected, lost, unreachable, left] = ['arrived', 'connected', 'lost', 'unreachable', 'left'].map(someone);
for (const [run, line] of [
  [[joined()], 'You joined lounge'],
  [[joined('alex', 'sam'), connected('sam'), connected('alex')], 'You joined lounge, with alex and sam'],
  [[joined('alex', 'sam'), unreachable('sam')], 'You joined lounge, with alex and sam · sam could not be reached'],
  [[arrived('jo')], 'jo joined, connecting'],
  [[arrived('jo'), connected('jo')], 'jo joined'],
  [[arrived('jo'), arrived('kim'), arrived('mika'), connected('kim'), connected('jo')], 'jo and kim joined · mika joined, connecting'],
  [[connected('jo')], 'jo connected'],
  [[arrived('jo'), connected('jo'), lost('jo'), connected('jo')], 'jo joined · jo lost connection · jo connected'],
  [[left('jo'), left('kim'), left('sam'), { text: 'alex started sharing a screen' }], 'jo, kim and sam left · alex started sharing a screen'],
]) {
  // Told twice, as each new happening has the whole line told again.
  told(run);
  if (told(run) !== line) wrong.push(`what happened was told as ${told(run)}\n    not ${line}`);
}
for (const [since, now, held] of [['20:58', '21:02', true], ['20:58', '21:03', false], ['23:58', '00:02', true], ['23:58', '00:03', false]]) {
  if (holds(since, now) !== held) wrong.push(`from ${since} to ${now} it ${held ? 'did not hold' : 'held'}`);
}

if (wrong.length) {
  console.error(wrong.join('\n'));
  process.exit(1);
}
