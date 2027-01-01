# What the page uses of others

The page draws formulas with KaTeX and colours code with highlight.js. Both
are kept here as their makers released them, and the server carries them in
its program and serves them under `/vendor/`. They are not fetched from
elsewhere, so reading a message tells nobody but the server anything.

| Folder | What | From | License |
|---|---|---|---|
| `katex-0.19.6` | `katex.min.js`, `katex.min.css` and the fonts as `woff2` | `dist/` of `katex-0.19.6.tgz` at registry.npmjs.org | MIT, the fonts under the SIL Open Font License |
| `highlight-11.13.0` | `highlight.min.js`, which knows the languages highlight.js calls common | `@highlightjs/cdn-assets` 11.13.0 at registry.npmjs.org | BSD-3-Clause |

The packages were checked against the registry's own checksums:

    katex-0.19.6.tgz        sha512-qGzJuAhb7s45cptNaUWwvDN2gPbsYpCcC5TfJDQGtPPCu4JJAAu15ajiBQUGbSODpgu1ZjDDPJoUEVtAONPdCw==
    cdn-assets-11.13.0.tgz  sha512-MLjGCvvXhQmBPuCFA0UWl7FGwL8mAsHASG6XJ2PdEq2ZGy/bVwEZRejnUIWzvfbtxUFR0ULNYU0jaw6pHjYJPg==

and the files here are, by `shasum -a 256`:

    44911655bc66ff7c0e5c0b9b60b6cc9a8f53aafee64c7e3398da672d306c5cf8  katex-0.19.6/katex.min.js
    f9ea30ee38c955057cbcddcf71e210cf1e257230751dbe4a106eb7944528594c  katex-0.19.6/katex.min.css
    06304a5de1d3fa5b5d4029e6036b083d061e9f023f27e1ee9cc03a504fa92aba  highlight-11.13.0/highlight.min.js

The style sheet also names each font as `woff` and `ttf`. Those are left
out: a browser that can show the page takes the `woff2`.

## Changing one for a newer one

The version is in the folder's name, and so in the address the page asks
at. What is at an address then never changes, and the server lets browsers
keep it for good. To change one:

1. Put the new files in a folder named for the new version, and take the
   old folder away.
2. Change the names in `VENDORED` in `src/lib.rs`, and `KATEX` or
   `HIGHLIGHT` in `app.js`.
3. Write the new checksums here.

`cargo test -p flowerchat-server` then checks that everything the page asks
for is served.
