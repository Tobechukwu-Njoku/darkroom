//! Mounted icons are read into a bounded snapshot. Validate the exact bytes we will serve,
//! including the end of the PNG stream, before publishing either alias.
use std::{
    fs::File,
    io::{self, Cursor, Read},
    path::Path,
};

use axum::body::Bytes;

use crate::config::Config;

pub(crate) const BUNDLED: &[u8] = include_bytes!("../../assets/icon.png");
const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const MAX_DECODED: usize = 16 * 1024 * 1024;

/// Check the mounted icon using the same limits as startup.
///
/// # Errors
/// Returns an error if an existing override is unreadable or invalid.
pub fn check_favicon(cfg: &Config) -> io::Result<()> {
    load(cfg, None).map(|_| ())
}

pub(crate) fn load(cfg: &Config, current: Option<&Bytes>) -> io::Result<Bytes> {
    let path = cfg.config_dir.join("favicon.png");
    read_icon(&path, current)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

fn read_icon(path: &Path, current: Option<&Bytes>) -> io::Result<Bytes> {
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
    if let Some(cached) = current.filter(|icon| icon.as_ref() == bytes) {
        return Ok(cached.clone());
    }
    validate(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(bytes.into())
}

fn validate(bytes: &[u8]) -> Result<(), png::DecodingError> {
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
        let current = read_icon(&path, None).expect("first decode");
        let same = read_icon(&path, Some(&current)).expect("unchanged");
        assert_eq!(current.as_ptr(), same.as_ptr());
    }

    #[test]
    fn reject_oversize_files_and_dimensions_before_allocating_pixels() {
        let dir = tempfile::tempdir().expect("config");
        let path = dir.path().join("favicon.png");
        File::create(&path)
            .expect("create")
            .set_len(MAX_FILE + 1)
            .expect("large file");
        let err = read_icon(&path, None).expect_err("file too large");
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
