//! Each lookup starts at a trusted directory. Never check a pathname and then
//! re-open it by name: the uploader can replace *any* component in between.
use std::{
    ffi::OsString,
    fs::File,
    io,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::Path,
};

use rustix::fs::{self, AtFlags, Dir, FileType, Mode, OFlags};
use serde::{Deserialize, Serialize};

const READ: OFlags = OFlags::RDONLY
    .union(OFlags::CLOEXEC)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NOCTTY)
    .union(OFlags::NONBLOCK);

pub(super) fn root(path: &Path) -> io::Result<File> {
    Ok(fs::open(path, READ | OFlags::DIRECTORY, Mode::empty())?.into())
}

// Unlike a configured mount, even the ancestors of a staging directory
// can be untrusted. Resolve the command line one directory fd at a time.
pub(super) fn staging_root(path: &Path) -> io::Result<File> {
    let mut dir = root(Path::new("."))?;
    for part in path.components() {
        dir = fs::openat(
            &dir,
            part.as_os_str(),
            READ | OFlags::DIRECTORY,
            Mode::empty(),
        )?
        .into();
    }
    Ok(dir)
}

pub(super) fn valid(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\0'])
}

pub(super) fn open(dir: &File, name: &str, directory: bool) -> io::Result<File> {
    if !valid(name) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let flags = if directory {
        READ | OFlags::DIRECTORY
    } else {
        READ
    };
    let file = File::from(fs::openat(dir, name, flags, Mode::empty())?);
    if !directory && !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

pub(super) fn source(root_dir: &Path, path: &str) -> io::Result<File> {
    relative(&root(root_dir)?, path)
}

pub(super) fn relative(dir: &File, path: &str) -> io::Result<File> {
    match path.rsplit_once('/') {
        Some((folder, name)) => open(&subdirectory(dir, folder)?, name, false),
        None => open(dir, path, false),
    }
}

/// Inspect the final component without following it or opening a special file.
pub(super) fn relative_type(dir: &File, path: &str) -> io::Result<FileType> {
    let parent;
    let (dir, name) = match path.rsplit_once('/') {
        Some((folder, name)) => {
            parent = subdirectory(dir, folder)?;
            (&parent, name)
        }
        None => (dir, path),
    };
    if !valid(name) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let stat = fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok(FileType::from_raw_mode(stat.st_mode))
}

pub(super) fn subdirectory(dir: &File, path: &str) -> io::Result<File> {
    path.split('/')
        .try_fold(dir.try_clone()?, |parent, part| open(&parent, part, true))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Entry {
    Directory,
    Regular { dev: u64, ino: u64 },
}

impl Entry {
    pub fn matches(self, file: &File) -> io::Result<bool> {
        let m = file.metadata()?;
        Ok(m.is_file()
            && self
                == Self::Regular {
                    dev: m.dev(),
                    ino: m.ino(),
                })
    }
}

/// Sort by the bytes on disk before any decoding, as in Node's readdir.
pub(super) fn entries(
    dir: &File,
    mut failed: impl FnMut(&str),
) -> io::Result<Vec<(OsString, Entry)>> {
    let mut entries = Vec::new();
    for item in Dir::read_from(dir)? {
        let item = item?;
        let name = item.file_name();
        if name.to_bytes().starts_with(b".") {
            continue;
        }
        let Ok(stat) = fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) else {
            if let Ok(name) = name.to_str() {
                failed(name);
            }
            continue;
        };
        let kind = match FileType::from_raw_mode(stat.st_mode) {
            FileType::Directory => Entry::Directory,
            FileType::RegularFile => Entry::Regular {
                dev: stat.st_dev,
                ino: stat.st_ino,
            },
            _ => continue,
        };
        entries.push((OsString::from_vec(name.to_bytes().to_owned()), kind));
    }
    entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

/// Only publish names that round-trip through UTF-8 and URL decoding.
/// A lossy replacement could alias a different file in the same folder.
pub(super) fn visible(dir: &File, failed: impl FnMut(&str)) -> io::Result<Vec<(String, Entry)>> {
    Ok(entries(dir, failed)?
        .into_iter()
        .filter_map(|(name, dir)| {
            let name = name.into_string().ok()?;
            valid(&name).then_some((name, dir))
        })
        .collect())
}

/// Size and mtime alone miss atomic replacements and edits with restored mtimes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stamp {
    pub size: u64,
    pub(super) mtime: (i64, i64),
    ctime: (i64, i64),
    dev: u64,
    ino: u64,
}

impl Stamp {
    pub fn identity(self) -> (u64, u64) {
        (self.dev, self.ino)
    }

    pub fn read(file: &File) -> io::Result<Self> {
        Ok(Self::from_metadata(&file.metadata()?))
    }

    pub fn from_metadata(m: &std::fs::Metadata) -> Self {
        Self {
            size: m.len(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
            dev: m.dev(),
            ino: m.ino(),
        }
    }

    pub fn differs_only_in_ctime(self, previous: Self) -> bool {
        self != previous
            && self
                == Self {
                    ctime: self.ctime,
                    ..previous
                }
    }
}
