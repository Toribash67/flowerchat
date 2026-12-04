//! Passes files from one client to another, straight between the two.
//!
//! Needs the GStreamer plugins the client uses and a network interface
//! other than loopback, but no audio device and no graphics card.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{Client, join, serve};
use flowerchat_client::session::{Command, FileInfo};

/// A folder of its own for one test, emptied first.
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("flowerchat-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// Bytes that do not repeat at the size of a piece, so that pieces out of
/// order or lost would show.
fn contents(length: usize) -> Vec<u8> {
    (0..length as u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect()
}

/// Waits until `client` has seen what `check` looks for.
async fn until<T>(client: &Client, what: &str, check: impl Fn(&common::Seen) -> Option<T>) -> T {
    for _ in 0..300 {
        if let Some(found) = check(&client.seen.lock().unwrap()) {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what} within half a minute");
}

/// Has `giver` offer the file at `path` and waits for `taker` to hear of
/// it.
async fn offer(giver: &Client, taker: &Client, path: &Path) -> FileInfo {
    let before = taker.seen.lock().unwrap().offered.len();
    giver.send(Command::OfferFile(path.to_owned()));
    until(taker, "the offer arrives", |seen| {
        seen.offered.get(before).cloned()
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_goes_from_one_to_the_other_when_asked_for() {
    gstreamer::init().unwrap();
    let url = serve().await;
    let folder = folder("files");

    let giver = join(&url, "giver", 0.0, true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let taker = join(&url, "taker", 0.0, true);
    tokio::time::sleep(Duration::from_secs(4)).await;

    // Large enough to fill the channel many times over, and not a whole
    // number of pieces.
    let large = contents(9 * 1024 * 1024 + 123);
    let original = folder.join("holiday photo.bin");
    std::fs::write(&original, &large).unwrap();
    let file = offer(&giver, &taker, &original).await;
    assert_eq!(file.name, "holiday photo.bin");
    assert_eq!(file.size, large.len() as u64);
    let shared = until(&giver, "the giver is told it shared", |seen| {
        seen.shared.first().cloned()
    })
    .await;
    assert_eq!(shared, file);

    // Offering sends nothing. Asking does.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(taker.seen.lock().unwrap().progress.is_empty());
    let copy = folder.join("copy.bin");
    taker.send(Command::FetchFile {
        from: giver.id(),
        id: file.id,
        to: copy.clone(),
    });
    let arrived = until(&taker, "the file arrives", |seen| {
        seen.received.first().cloned()
    })
    .await;
    assert_eq!(arrived, copy);
    assert!(std::fs::read(&copy).unwrap() == large, "byte for byte");
    assert!(!folder.join("copy.bin.part").exists());
    let progress = taker.seen.lock().unwrap().progress.clone();
    assert!(progress.len() > 1, "progress is reported on the way");
    assert!(progress.is_sorted() && *progress.last().unwrap() < large.len() as u64);

    // An empty file arrives too, though nothing is sent for it.
    let empty = folder.join("empty.txt");
    std::fs::write(&empty, b"").unwrap();
    let file = offer(&giver, &taker, &empty).await;
    let copy = folder.join("empty copy.txt");
    taker.send(Command::FetchFile {
        from: giver.id(),
        id: file.id,
        to: copy.clone(),
    });
    until(&taker, "the empty file arrives", |seen| {
        seen.received.get(1).cloned()
    })
    .await;
    assert_eq!(std::fs::read(&copy).unwrap(), b"");

    // A file that is gone by the time it is asked for is said to be.
    let fleeting = folder.join("fleeting.txt");
    std::fs::write(&fleeting, b"here today").unwrap();
    let file = offer(&giver, &taker, &fleeting).await;
    std::fs::remove_file(&fleeting).unwrap();
    let copy = folder.join("fleeting copy.txt");
    taker.send(Command::FetchFile {
        from: giver.id(),
        id: file.id,
        to: copy.clone(),
    });
    let reason = until(&taker, "the failure is reported", |seen| {
        seen.problems.first().cloned()
    })
    .await;
    assert!(reason.contains("no longer where it was"), "{reason}");
    assert!(!copy.exists() && !folder.join("fleeting copy.txt.part").exists());

    // Nor is anything to be had that was never offered.
    taker.send(Command::FetchFile {
        from: giver.id(),
        id: 999,
        to: folder.join("never.bin"),
    });
    let reason = until(&taker, "the refusal is reported", |seen| {
        seen.problems.get(1).cloned()
    })
    .await;
    assert!(reason.contains("no such file"), "{reason}");

    // What the giver could not offer, it is told.
    giver.send(Command::OfferFile(folder.clone()));
    let reason = until(&giver, "the giver is told", |seen| {
        seen.problems.first().cloned()
    })
    .await;
    assert!(reason.contains("is not a file"), "{reason}");

    // The voice went on through all of it.
    assert!(taker.median_delay().await < 150.0);
    let _ = std::fs::remove_dir_all(&folder);
}
