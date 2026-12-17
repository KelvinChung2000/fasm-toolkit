use std::path::{Path, PathBuf};
use tempfile::TempDir;

pub fn database() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/two-tile")
}

pub fn edited_database(edit: impl Fn(&Path, String) -> (PathBuf, String)) -> TempDir {
    let copy = tempfile::tempdir().unwrap();
    for entry in files(&database()) {
        let text = std::fs::read_to_string(&entry).unwrap();
        let (path, text) = edit(entry.strip_prefix(database()).unwrap(), text);
        let target = copy.path().join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, text).unwrap();
    }
    copy
}

fn files(directory: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(directory)
        .unwrap()
        .flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}
