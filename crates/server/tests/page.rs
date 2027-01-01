//! The page's own reading of what the app reads too, run in Node.
//!
//! The page is a script and the app is Rust, so what both must agree on
//! is written twice. These run the page's half where Node is installed,
//! which it is where the server's tests run before an image is built.

use std::path::Path;
use std::process::Command;

/// Math written the way Typst has it becomes the same LaTeX on the page
/// as in the app, and KaTeX typesets all of it. What happens in a room is
/// told in the same words.
#[test]
fn the_page_reads_and_tells_as_the_app_does() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ran = Command::new("node")
        .arg(here.join("tests/page.js"))
        .arg(here.join("static"))
        .arg(here.join("../app/tests/typst-cases.txt"))
        .output();
    let ran = match ran {
        Ok(ran) => ran,
        // Without Node there is nothing to run it in. Where the tests
        // run for a release, that is a fault and not a reason to skip.
        Err(error) if std::env::var_os("CI").is_none() => {
            eprintln!("not checked, as node could not be run: {error}");
            return;
        }
        Err(error) => panic!("node could not be run: {error}"),
    };
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
}
