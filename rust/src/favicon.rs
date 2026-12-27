//! Mounted icons are read into a bounded snapshot. Validate the exact bytes we will serve,
//! including the end of the PNG stream, before publishing either alias.
use std::{
    fs::File,
    io::{self, Cursor, Read},
    path::Path,
    sync::Arc,
};

use arc_swap::ArcSwapOption;
use axum::body::Bytes;

use crate::config::Config;

pub(crate) const BUNDLED: &[u8] = include_bytes!("../../assets/icon.png");
pub(crate) const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const MAX_DECODED: usize = 16 * 1024 * 1024;

/// An icon is optional. Report a broken override without rejecting a usable configuration.
pub fn check_favicon(cfg: &Config) {
    Loader::default().load(
        &cfg.config_dir.join("favicon.png"),
        &Bytes::from_static(BUNDLED),
    );
}

#[derive(Debug)]
struct Failure {
    message: String,
    rejected: Option<Bytes>,
}

/// Only the serial refresh worker uses this after startup. Remember at most one rejected
/// input, so a file left half-written costs neither a decode nor a warning every poll.
#[derive(Debug, Default)]
pub(crate) struct Loader {
    failure: ArcSwapOption<Failure>,
}

impl Loader {
    pub(crate) fn load(&self, path: &Path, current: &Bytes) -> Bytes {
        let previous = self.failure.load();
        let mut rejected = None;
        let error = match read_icon(path) {
            Ok(bytes) if previous.as_ref().and_then(|f| f.rejected.as_ref()) == Some(&bytes) => {
                return current.clone();
            }
            Ok(bytes) if bytes == *current => {
                self.failure.store(None);
                return current.clone();
            }
            Ok(bytes) => match validate(&bytes) {
                Ok(()) => {
                    self.failure.store(None);
                    return bytes;
                }
                Err(error) => {
                    rejected = Some(bytes);
                    error.to_string()
                }
            },
            Err(error) => error.to_string(),
        };
        let message = format!("cannot use favicon.png in the Config folder: {error}");
        if previous.as_ref().is_none_or(|f| f.message != message) {
            tracing::warn!("{message}; keeping the last valid favicon or bundled default");
        }
        self.failure
            .store(Some(Arc::new(Failure { message, rejected })));
        current.clone()
    }
}

fn read_icon(path: &Path) -> io::Result<Bytes> {
    // Only a missing entry means "use the default". A dangling symlink is an error.
    let metadata = match path.symlink_metadata() {
        Ok(entry) if entry.is_symlink() => path.metadata()?,
        Ok(entry) => entry,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Bytes::from_static(BUNDLED)),
        Err(e) => return Err(e),
    };
    if !metadata.is_file() || metadata.len() > MAX_FILE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a PNG file of at most 4 MiB",
        ));
    }
    // The file may grow or be replaced between stat and read.
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "PNG exceeds 4 MiB",
        ));
    }
    Ok(bytes.into())
}

pub(crate) fn validate(bytes: &[u8]) -> Result<(), png::DecodingError> {
    validate_png(bytes, true)
}

pub(crate) fn validate_png(bytes: &[u8], allow_animation: bool) -> Result<(), png::DecodingError> {
    let mut options = png::DecodeOptions::default();
    options.set_ignore_checksums(false);
    options.set_skip_ancillary_crc_failures(false);
    let mut input = Cursor::new(bytes);
    let mut decoder = png::Decoder::new_with_options(&mut input, options);
    decoder.set_limits(png::Limits { bytes: MAX_DECODED });
    decoder.set_transformations(png::Transformations::EXPAND);
    let header = decoder.read_header_info()?;
    if header.width.max(header.height) > MAX_SIDE {
        return Err(png::DecodingError::LimitsExceeded);
    }
    let mut reader = decoder.read_info()?;
    // The decoder's own budget excludes our output buffer. Bound total frame work too.
    // In APNG the default image can be separate from the animation.
    let info = reader.info();
    if !allow_animation && info.animation_control.is_some() {
        return Err(io::Error::other("expected a static PNG").into());
    }
    let frames = info.animation_control.map_or(1, |animation| {
        u64::from(animation.num_frames) + u64::from(info.frame_control.is_none())
    });
    let size = reader
        .output_buffer_size()
        .filter(|&size| size > 0 && frames <= (MAX_DECODED / size) as u64)
        .ok_or(png::DecodingError::LimitsExceeded)?;
    let mut pixels = vec![0; size];
    for _ in 0..frames {
        reader.next_frame(&mut pixels)?;
    }
    reader.finish()?;
    if input.position() != bytes.len() as u64 {
        return Err(
            io::Error::new(io::ErrorKind::InvalidData, "trailing data after PNG end").into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_mounted_bytes_reuse_the_validated_snapshot() {
        let dir = tempfile::tempdir().expect("config");
        let path = dir.path().join("favicon.png");
        std::fs::write(&path, BUNDLED).expect("mount");
        let loader = Loader::default();
        let current = loader.load(&path, &Bytes::new());
        assert_eq!(current.as_ref(), BUNDLED);
        let same = loader.load(&path, &current);
        assert_eq!(current.as_ptr(), same.as_ptr());
    }

    #[test]
    fn a_rejected_snapshot_is_remembered_only_until_recovery() {
        let dir = tempfile::tempdir().expect("config");
        let path = dir.path().join("favicon.png");
        let old = Bytes::from_static(BUNDLED);
        let loader = Loader::default();
        std::fs::write(&path, &BUNDLED[..8]).expect("partial PNG");
        assert_eq!(loader.load(&path, &old), old);
        let first = loader.failure.load_full().expect("failure recorded");
        assert!(first.message.contains("cannot use favicon.png"));
        assert!(first.message.contains("Config folder"));
        assert!(!first.message.contains(&dir.path().display().to_string()));
        assert_eq!(loader.load(&path, &old), old);
        assert!(Arc::ptr_eq(
            &first,
            &loader.failure.load_full().expect("same failure")
        ));
        std::fs::write(&path, BUNDLED).expect("finish PNG");
        assert_eq!(loader.load(&path, &old), old);
        assert!(loader.failure.load().is_none());
    }

    #[test]
    fn reject_oversize_files_and_dimensions_before_allocating_pixels() {
        let dir = tempfile::tempdir().expect("config");
        let path = dir.path().join("favicon.png");
        File::create(&path)
            .expect("create")
            .set_len(MAX_FILE + 1)
            .expect("large file");
        let err = read_icon(&path).expect_err("file too large");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("4 MiB"));

        let mut wide = Vec::new();
        let mut writer = png::Encoder::new(&mut wide, MAX_SIDE + 1, 1)
            .write_header()
            .expect("header");
        writer
            .write_image_data(&vec![0; MAX_SIDE as usize + 1])
            .expect("pixels");
        writer.finish().expect("end");
        assert!(matches!(
            validate(&wide),
            Err(png::DecodingError::LimitsExceeded)
        ));
    }
}
