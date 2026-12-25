//! The last app files that the user opened, to open them again in one click.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// As many as fit side by side.
const LIMIT: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFile {
    pub path: PathBuf,
    pub name: Option<String>,
    pub version: Option<String>,
}

fn path() -> PathBuf {
    crate::defaults::get_data_path().join("recent_files.json")
}

/// The files that are still there, newest first.
pub fn load() -> Vec<RecentFile> {
    load_from(&path())
}

/// Puts a file first in the list.
pub fn remember(file: RecentFile) {
    if let Err(e) = remember_in(&path(), file) {
        log::warn!("Can't save the recent files: {e}");
    }
}

fn load_from(list: &Path) -> Vec<RecentFile> {
    let mut files: Vec<RecentFile> = std::fs::read(list)
        .ok()
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_default();
    files.retain(|file| file.path.exists());
    files
}

fn remember_in(list: &Path, file: RecentFile) -> std::io::Result<()> {
    let mut files = load_from(list);
    files.retain(|other| other.path != file.path);
    files.insert(0, file);
    files.truncate(LIMIT);
    std::fs::write(list, serde_json::to_vec(&files)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_files_that_exist_are_listed_once() {
        let dir = std::env::temp_dir().join(format!("recent_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let list = dir.join("list.json");
        let names = || -> Vec<String> {
            load_from(&list).into_iter().filter_map(|file| file.name).collect()
        };
        assert!(names().is_empty());
        for name in ["a", "b", "c", "d", "b"] {
            let path = dir.join(name);
            std::fs::write(&path, "").unwrap();
            let file = RecentFile { path, name: Some(name.to_string()), version: None };
            remember_in(&list, file).unwrap();
        }
        assert_eq!(names(), ["b", "d", "c"]);
        std::fs::remove_file(dir.join("d")).unwrap();
        assert_eq!(names(), ["b", "c"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
