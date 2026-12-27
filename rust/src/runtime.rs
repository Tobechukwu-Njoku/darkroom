//! Process setup for the shell-free image.
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::time::Duration;

use rustix::process::{Gid, Uid, getegid, geteuid};
use rustix::thread::{set_thread_groups, set_thread_res_gid, set_thread_res_uid};
use tempfile::{Builder, TempDir};

fn id(name: &str, value: Option<&OsStr>, default: u32) -> io::Result<u32> {
    let Some(value) = value else {
        return Ok(default);
    };
    value
        .to_str()
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .filter(|n| *n > 0 && *n < u32::MAX)
        .ok_or_else(|| io::Error::other(format!("invalid {name}: expected a non-root numeric ID")))
}

/// Linux credentials are per-thread. Call before starting Tokio, Rayon or any
/// other threads, and before opening even the optional .env file.
pub fn drop_privileges() -> io::Result<()> {
    let uid = std::env::var_os("PUID");
    let gid = std::env::var_os("PGID");
    if !geteuid().is_root() {
        if uid.is_some() || gid.is_some() {
            tracing::warn!(
                "PUID/PGID ignored: already running as a non-root user. Grant folder access to the container user."
            );
        }
        return Ok(());
    }

    let uid = Uid::from_raw(id("PUID", uid.as_deref(), 99)?);
    let gid = Gid::from_raw(id("PGID", gid.as_deref(), 100)?);
    set_thread_groups(&[])?;
    set_thread_res_gid(gid, gid, gid)?;
    set_thread_res_uid(uid, uid, uid)?;
    Ok(())
}

fn describe(dir: &Path) -> String {
    let owner = fs::metadata(dir).map_or_else(
        |_| "owner and mode unknown".to_owned(),
        |m| {
            format!(
                "owner={}:{} mode={:04o}",
                m.uid(),
                m.gid(),
                m.mode() & 0o7777
            )
        },
    );
    format!(
        "(uid={} gid={} {owner})",
        geteuid().as_raw(),
        getegid().as_raw(),
    )
}

pub fn check_readable(dir: &Path, setting: &str, mapping: &str) {
    if let Err(error) = fs::read_dir(dir) {
        tracing::warn!(
            "cannot read {setting} {}: {error}. Check the folder mapping (Unraid {mapping}) and give the app user read and execute permissions on the folder.",
            describe(dir)
        );
    }
}

fn probe(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    if !dir.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("expected a cache directory"));
    }
    Builder::new()
        .prefix(".darkroom-probe-")
        .tempfile_in(dir)?
        .close()
}

/// Keep the guard alive until the server shuts down. The watcher and the
/// encoders must all see the same directory from the first scan onwards.
pub fn cache_fallback(dir: &Path) -> Option<TempDir> {
    let error = probe(dir).err()?;
    tracing::warn!(
        "cache not writable {}: {}. Map a writable folder to CACHE_DIR (Unraid Path 02: Photo Cache → /app/.cache) and grant the app user write access.",
        describe(dir),
        error.kind()
    );
    match Builder::new()
        .prefix("darkroom-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
    {
        Ok(temp) => {
            tracing::warn!("using temporary cache. Previews will need rebuilding after restart.");
            Some(temp)
        }
        Err(error) => {
            // The pipeline can still serve originals without a writable cache.
            tracing::warn!("temporary cache unavailable: {error}");
            None
        }
    }
}

/// Check the rendered route map without loading content or starting any workers.
pub fn healthcheck(port: u16) -> io::Result<()> {
    let timeout = Duration::from_secs(2);
    let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")?;
    let mut response = String::new();
    stream.take(8192).read_to_string(&mut response)?;
    if response.starts_with("HTTP/1.1 200 ")
        && response
            .split_once("\r\n\r\n")
            .is_some_and(|(_, body)| body == darkroom::HEALTHZ_BODY)
    {
        Ok(())
    } else {
        Err(io::Error::other("unexpected response from /healthz"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_ids_must_be_non_root_and_not_the_unchanged_sentinel() {
        assert_eq!(id("PUID", None, 99).expect("default"), 99);
        assert_eq!(id("PGID", Some("123".as_ref()), 100).expect("group"), 123);
        for invalid in [
            "",
            "0",
            "00",
            "-1",
            "+9",
            "12a",
            " 42",
            "4294967295",
            "4294967296",
        ] {
            assert!(id("PUID", Some(invalid.as_ref()), 99).is_err());
        }
    }

    #[test]
    fn probe_leaves_no_files_and_fallback_is_private_and_scoped() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let cache = root.path().join("cache");
        assert!(cache_fallback(&cache).is_none());
        assert!(cache.read_dir()?.next().is_none());
        let file = cache.join("file");
        fs::write(&file, "keep")?;
        let guard = cache_fallback(&file).expect("fallback");
        let path = guard.path().to_owned();
        assert_eq!(path.metadata()?.mode() & 0o777, 0o700);
        drop(guard);
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(file)?, "keep");
        Ok(())
    }
}
