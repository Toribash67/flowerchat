//! Where the files that are fetched from the room go on this machine, and
//! how the system is asked to show them.

use std::path::{Path, PathBuf};

/// The largest picture that is fetched without being asked for, so that
/// it can be shown in the chat. A larger one waits for its button, like
/// any other file.
pub const SHOWN_UNASKED_AT_MOST: u64 = 25 * 1024 * 1024;

/// The folder that downloads go to: the system's own, or failing that the
/// home folder, or failing that too the folder for temporary files.
pub fn downloads() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
}

/// The folder for pictures that are fetched only to be shown. It is this
/// run's own, and is emptied when the app closes.
pub fn shown() -> PathBuf {
    std::env::temp_dir().join(format!("flowerchat-{}", std::process::id()))
}

/// A path in `folder` for a file called `name` that nothing is at yet, nor
/// on its way to: the name itself if it is free, and otherwise the name
/// with a number after it. `name` is taken to be safe to save under, as
/// the names of files from the room are.
pub fn free_path(folder: &Path, name: &str) -> PathBuf {
    let taken = |path: &Path| {
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        path.exists() || Path::new(&part).exists()
    };
    let plain = folder.join(name);
    if !taken(&plain) {
        return plain;
    }
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem, format!(".{ending}")),
        _ => (name, String::new()),
    };
    (1..)
        .map(|number| folder.join(format!("{stem} ({number}){ending}")))
        .find(|path| !taken(path))
        .expect("there is always another number")
}

/// Shows where `path` is, in the system's file manager: with the file
/// picked out where the file manager can be told to, and its folder
/// otherwise.
pub fn reveal(path: &Path) {
    #[cfg(windows)]
    {
        // Explorer takes the switch and the path as one argument.
        let mut pick = std::ffi::OsString::from("/select,");
        pick.push(path);
        if std::process::Command::new("explorer")
            .arg(pick)
            .spawn()
            .is_ok()
        {
            return;
        }
    }
    if let Some(folder) = path.parent()
        && let Err(err) = open::that_detached(folder)
    {
        tracing::warn!("cannot show {}: {err}", folder.display());
    }
}

/// Opens `path` in whatever the system opens such a file with.
pub fn open(path: &Path) {
    if let Err(err) = open::that_detached(path) {
        tracing::warn!("cannot open {}: {err}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let folder = std::env::temp_dir().join(format!("flowerchat-free-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(free_path(&folder, "notes.txt"), folder.join("notes.txt"));

        std::fs::write(folder.join("notes.txt"), b"").unwrap();
        assert_eq!(
            free_path(&folder, "notes.txt"),
            folder.join("notes (1).txt")
        );
        // One that is still arriving has its name too.
        std::fs::write(folder.join("notes (1).txt.part"), b"").unwrap();
        assert_eq!(
            free_path(&folder, "notes.txt"),
            folder.join("notes (2).txt")
        );

        std::fs::write(folder.join("Makefile"), b"").unwrap();
        assert_eq!(free_path(&folder, "Makefile"), folder.join("Makefile (1)"));
        std::fs::write(folder.join(".profile"), b"").unwrap();
        assert_eq!(free_path(&folder, ".profile"), folder.join(".profile (1)"));
        std::fs::write(folder.join("a.tar.gz"), b"").unwrap();
        assert_eq!(free_path(&folder, "a.tar.gz"), folder.join("a.tar (1).gz"));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
