//! Offline only. Reuse the quality check's verified bytes and directory handle.
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

use super::files::{self, Stamp};

const MAX_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const MAX_PATH_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Duplicates {
    candidates: HashMap<[u8; 32], Candidate>,
    bytes: u64,
    path_bytes: usize,
    pub checked: usize,
    pub incomplete: bool,
}

struct Candidate {
    stamp: Stamp,
    paths: Vec<String>,
}

impl Duplicates {
    pub(super) fn record(&mut self, root: &File, path: &Path, stamp: Stamp, bytes: &[u8]) {
        let Some(path) = path.to_str() else {
            self.incomplete = true;
            return;
        };
        if stamp.size > MAX_BYTES - self.bytes || path.len() > MAX_PATH_BYTES - self.path_bytes {
            self.incomplete = true;
            return;
        }
        self.bytes += stamp.size;
        self.path_bytes += path.len();
        let candidate = self
            .candidates
            .entry(Sha256::digest(bytes).into())
            .or_insert_with(|| Candidate {
                stamp,
                paths: Vec::new(),
            });
        // Only one comparison per hit, even for a folder full of copies.
        // Never report a digest match alone, or guess if the first file changed.
        if !candidate.paths.is_empty() && !candidate.matches(root, bytes).unwrap_or(false) {
            self.incomplete = true;
            // Previously confirmed paths could now point at different bytes.
            // Start again with the current file as the reference for later copies.
            self.checked -= candidate.paths.len();
            candidate.paths.clear();
            candidate.stamp = stamp;
        }
        candidate.paths.push(path.to_owned());
        self.checked += 1;
    }

    pub(crate) fn groups(self) -> Vec<Vec<String>> {
        let mut groups = Vec::new();
        for mut candidate in self.candidates.into_values() {
            if candidate.paths.len() > 1 {
                candidate.paths.sort_unstable();
                groups.push(candidate.paths);
            }
        }
        groups.sort_unstable();
        groups
    }
}

impl Candidate {
    fn matches(&self, root: &File, bytes: &[u8]) -> io::Result<bool> {
        let mut first = files::relative(root, &self.paths[0])?;
        if Stamp::read(&first)? != self.stamp || self.stamp.size != bytes.len() as u64 {
            return Ok(false);
        }
        let mut buffer = [0; 16 * 1024];
        for chunk in bytes.chunks(buffer.len()) {
            let block = &mut buffer[..chunk.len()];
            first.read_exact(block)?;
            if block != chunk {
                return Ok(false);
            }
        }
        Ok(Stamp::read(&first)? == self.stamp)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn compare_every_byte_and_refuse_a_replaced_parent() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = files::staging_root(dir.path())?;
        let album = dir.path().join("album");
        fs::create_dir(&album)?;
        let path = Path::new("album/first.png");
        let mut bytes = vec![1; 40_000];
        fs::write(dir.path().join(path), &bytes)?;
        let stamp = Stamp::read(&files::relative(&root, "album/first.png")?)?;
        let mut index = Duplicates::default();
        index.record(&root, path, stamp, &bytes);
        let candidate = index.candidates.values().next().expect("first file");
        assert!(candidate.matches(&root, &bytes)?);
        bytes[39_999] = 2;
        assert!(!candidate.matches(&root, &bytes)?);
        bytes[39_999] = 1;
        index.record(&root, Path::new("second.png"), stamp, &bytes);
        assert_eq!(index.checked, 2);
        assert!(!index.incomplete);

        let moved = dir.path().join("moved");
        fs::rename(&album, &moved)?;
        symlink(moved, album)?;
        index.record(&root, Path::new("third.png"), stamp, &bytes);
        assert!(index.incomplete);
        assert_eq!(index.checked, 1);
        assert_eq!(index.groups(), Vec::<Vec<String>>::new());
        Ok(())
    }

    #[test]
    fn exhausted_budgets_skip_unverified_matches() -> io::Result<()> {
        let mut file = tempfile::tempfile()?;
        io::Write::write_all(&mut file, b"photo")?;
        let stamp = Stamp::read(&file)?;
        for (bytes, path_bytes) in [(MAX_BYTES - 4, 0), (0, MAX_PATH_BYTES - 4)] {
            let mut index = Duplicates {
                bytes,
                path_bytes,
                ..Duplicates::default()
            };
            index.record(&file, Path::new("a.png"), stamp, b"photo");
            assert!(index.incomplete);
            assert_eq!(index.checked, 0);
            assert!(index.candidates.is_empty());
        }
        Ok(())
    }
}
