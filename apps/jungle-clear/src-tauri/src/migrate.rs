//! Carries data over from the app's old name, Jungle Clear
//! (`dev.kumewata.jungleclear`), so renaming it to Jungle Lap keeps the
//! user's routes, references, trials and recordings.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Identifier the app had as Jungle Clear: the name of its data folder.
pub const OLD_IDENTIFIER: &str = "dev.kumewata.jungleclear";

/// Recordings folder name under the video directory before the rename.
pub const OLD_RECORDINGS_DIR_NAME: &str = "Jungle Clear";

const STORE_FILE: &str = "store.json";

/// Copies the files directly in `old` to `new` when `new` has no store and
/// `old` has one. `old` is left as it was. The store is copied last, so a
/// copy cut short is retried on the next start. Returns whether it copied.
pub fn copy_app_data(old: &Path, new: &Path) -> io::Result<bool> {
    if new.join(STORE_FILE).exists() || !old.join(STORE_FILE).is_file() {
        return Ok(false);
    }
    fs::create_dir_all(new)?;
    for entry in fs::read_dir(old)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.file_name() != STORE_FILE {
            fs::copy(entry.path(), new.join(entry.file_name()))?;
        }
    }
    fs::copy(old.join(STORE_FILE), new.join(STORE_FILE))?;
    Ok(true)
}

/// The recordings folder under `videos`: `new_name`, after moving the old
/// folder there when only the old one exists. If the move fails the old
/// folder is used as it is, so its recordings stay readable. Recording ids
/// are folder names relative to this folder, so trials still find them.
pub fn recordings_root(videos: &Path, new_name: &str) -> PathBuf {
    let new = videos.join(new_name);
    let old = videos.join(OLD_RECORDINGS_DIR_NAME);
    if new.exists() || !old.is_dir() {
        return new;
    }
    match fs::rename(&old, &new) {
        Ok(()) => new,
        Err(err) => {
            eprintln!(
                "could not move recordings from {} to {} ({err}); reading the old folder",
                old.display(),
                new.display()
            );
            old
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("jungle-lap-migrate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn copies_every_file_and_keeps_the_old_ones() {
        let root = dir("copy");
        let old = root.join("old");
        let new = root.join("new");
        fs::create_dir_all(old.join("EBWebView")).unwrap();
        fs::write(old.join("store.json"), r#"{"trials":[]}"#).unwrap();
        fs::write(old.join("reviews.json"), "[1]").unwrap();

        assert!(copy_app_data(&old, &new).unwrap());

        assert_eq!(
            fs::read_to_string(new.join("store.json")).unwrap(),
            r#"{"trials":[]}"#
        );
        assert_eq!(fs::read_to_string(new.join("reviews.json")).unwrap(), "[1]");
        assert!(!new.join("EBWebView").exists());
        assert!(old.join("store.json").exists());
        assert!(old.join("reviews.json").exists());
    }

    #[test]
    fn leaves_an_existing_new_store_alone() {
        let root = dir("keep");
        let old = root.join("old");
        let new = root.join("new");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("store.json"), "old").unwrap();
        fs::write(old.join("reviews.json"), "old").unwrap();
        fs::write(new.join("store.json"), "new").unwrap();

        assert!(!copy_app_data(&old, &new).unwrap());

        assert_eq!(fs::read_to_string(new.join("store.json")).unwrap(), "new");
        assert!(!new.join("reviews.json").exists());
    }

    #[test]
    fn does_nothing_without_an_old_store() {
        let root = dir("none");
        let old = root.join("old");
        let new = root.join("new");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("reviews.json"), "[]").unwrap();

        assert!(!copy_app_data(&old, &new).unwrap());
        assert!(!copy_app_data(&root.join("missing"), &new).unwrap());
        assert!(!new.exists());
    }

    #[test]
    fn retries_a_copy_cut_short_before_the_store() {
        let root = dir("retry");
        let old = root.join("old");
        let new = root.join("new");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("store.json"), "old").unwrap();
        fs::write(old.join("reviews.json"), "old").unwrap();
        // Only the first file made it last time.
        fs::write(new.join("reviews.json"), "half").unwrap();

        assert!(copy_app_data(&old, &new).unwrap());

        assert_eq!(fs::read_to_string(new.join("store.json")).unwrap(), "old");
        assert_eq!(fs::read_to_string(new.join("reviews.json")).unwrap(), "old");
    }

    #[test]
    fn moves_the_old_recordings_folder() {
        let videos = dir("move");
        let old = videos.join("Jungle Clear").join("20261130-123456-789");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("recording.json"), "{}").unwrap();

        let root = recordings_root(&videos, "Jungle Lap");

        assert_eq!(root, videos.join("Jungle Lap"));
        assert!(root.join("20261130-123456-789/recording.json").exists());
        assert!(!videos.join("Jungle Clear").exists());
    }

    #[test]
    fn keeps_an_existing_new_recordings_folder() {
        let videos = dir("both");
        fs::create_dir_all(videos.join("Jungle Clear").join("a")).unwrap();
        fs::create_dir_all(videos.join("Jungle Lap").join("b")).unwrap();

        let root = recordings_root(&videos, "Jungle Lap");

        assert_eq!(root, videos.join("Jungle Lap"));
        assert!(videos.join("Jungle Clear").join("a").exists());
    }

    #[test]
    fn names_the_new_folder_when_there_is_nothing_to_move() {
        let videos = dir("empty");

        let root = recordings_root(&videos, "Jungle Lap");

        assert_eq!(root, videos.join("Jungle Lap"));
        assert!(!root.exists());
    }
}
