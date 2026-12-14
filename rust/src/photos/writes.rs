//! Keep write notifications separate from the published page generation.
//! The inotify callback only records events. File I/O stays on the scan worker.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use notify::{
    EventKind,
    event::{AccessKind, AccessMode, ModifyKind, RenameMode},
};

use super::{files::Stamp, is_image};

pub(crate) const QUIET: Duration = Duration::from_secs(1);

#[derive(Debug)]
enum State {
    Complete,
    Sample { stamp: Stamp, since: Instant },
}

#[derive(Default, Debug)]
pub(crate) struct Writes {
    paths: Mutex<HashMap<String, State>>,
    retry: AtomicBool,
    cache_busy: AtomicBool,
    // At most one optional precheck per coalesced batch. This is never a
    // source of manifest entries or a substitute for reconciliation.
    candidate: Mutex<Option<PathBuf>>,
}

impl Writes {
    pub(crate) fn observe(&self, root: &Path, event: notify::Result<notify::Event>) -> bool {
        let close = EventKind::Access(AccessKind::Close(AccessMode::Write));
        if matches!(&event,Ok(e) if e.kind.is_access() && e.kind != close) {
            return false;
        }
        let mut paths = self.paths.lock().expect("write events");
        let Ok(event) = event else {
            paths.clear();
            return true;
        };
        if event.need_rescan() {
            paths.clear();
        }
        for path in &event.paths {
            let finished = event.kind == close
                || (matches!(
                    event.kind,
                    EventKind::Modify(ModifyKind::Name(RenameMode::To | RenameMode::Both))
                ) && event.paths.last() == Some(path));
            if finished
                && path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.starts_with("v3-") && s.strip_suffix(".webp").is_some())
            {
                *self.candidate.lock().expect("cache candidate") = Some(path.clone());
            }
            let Some(name) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
                continue;
            };
            // A directory move can strand the entire subtree without close
            // events. Clear both prefixes, with component boundaries.
            if event.kind.is_remove()
                || event.kind.is_create()
                || matches!(event.kind, EventKind::Modify(ModifyKind::Name(_)))
            {
                paths.retain(|key, _| !Path::new(key).starts_with(name));
            }
            if is_image(name) {
                if finished {
                    paths.insert(name.to_owned(), State::Complete);
                } else if matches!(event.kind, EventKind::Modify(ModifyKind::Data(_))) {
                    paths.remove(name);
                }
            }
        }
        true
    }

    pub(super) fn take_candidate(&self) -> Option<PathBuf> {
        self.candidate.lock().expect("cache candidate").take()
    }

    pub(super) fn ready(
        &self,
        path: &str,
        stamp: Stamp,
        known: bool,
        file: &std::fs::File,
    ) -> bool {
        let mut paths = self.paths.lock().expect("write events");
        let state = paths.get(path);
        if known || matches!(state, Some(State::Complete)) {
            paths.remove(path);
            return true;
        }
        if let Some(State::Sample {
            stamp: previous,
            since,
        }) = state
            && *previous == stamp
        {
            let elapsed = since.elapsed();
            if elapsed >= QUIET {
                // A copy can start before the watch is installed. A quiet
                // stamp alone cannot distinguish it from a finished file.
                drop(paths);
                // A moved directory has no close event for its children.
                // Retry ambiguous WebP frames even without another event.
                let webp = super::metadata::is_webp(file, stamp.size);
                if webp && elapsed >= QUIET * 2 {
                    return super::webp::confirm(file, stamp.size);
                }
                let complete = super::metadata::complete(file, stamp.size);
                if !webp || complete {
                    return complete;
                }
            }
        } else {
            paths.insert(
                path.to_owned(),
                State::Sample {
                    stamp,
                    since: Instant::now(),
                },
            );
        }
        self.retry.store(true, Ordering::Relaxed);
        false
    }

    pub(super) fn retry_cache(&self) {
        self.cache_busy.store(true, Ordering::Relaxed);
    }

    pub(crate) fn next_poll(&self, contention: &mut usize) -> Duration {
        // Unlocking a directory emits no filesystem event. Keep short holds
        // responsive, but limit sustained contention to one retry per second.
        const BACKOFF_MS: [u64; 9] = [25, 50, 75, 100, 100, 100, 200, 400, 800];
        let pending = self.retry.swap(false, Ordering::Relaxed);
        if self.cache_busy.swap(false, Ordering::Relaxed) {
            let delay = BACKOFF_MS.get(*contention).copied().unwrap_or(1000);
            *contention = (*contention + 1).min(BACKOFF_MS.len());
            return Duration::from_millis(delay);
        }
        *contention = 0;
        if pending {
            QUIET
        } else {
            Duration::from_secs(30)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_retry_backs_off_and_resets_after_success() {
        let writes = Writes::default();
        let mut contention = 0;
        for ms in [25, 50, 75, 100, 100, 100, 200, 400, 800, 1000, 1000] {
            writes.retry_cache();
            assert_eq!(writes.next_poll(&mut contention), Duration::from_millis(ms));
        }
        assert_eq!(writes.next_poll(&mut contention), Duration::from_secs(30));
        writes.retry_cache();
        assert_eq!(writes.next_poll(&mut contention), Duration::from_millis(25));
    }

    #[test]
    fn orphaned_data_requires_a_stable_complete_image() -> std::io::Result<()> {
        use std::io::Write;
        let jpeg = include_bytes!("../../tests/fixtures/wide.jpeg");
        let mut upload = tempfile::NamedTempFile::new()?;
        let file = upload.reopen()?;
        let name = "film/drop.jpg";
        let mut writes = Writes::default();
        let data = notify::Event::new(EventKind::Modify(ModifyKind::Data(
            notify::event::DataChange::Any,
        )))
        .add_path(Path::new(name).into());
        let age = |writes: &mut Writes| {
            let Some(State::Sample { since, .. }) =
                writes.paths.get_mut().expect("events").get_mut(name)
            else {
                panic!("write sample")
            };
            *since = Instant::now().checked_sub(QUIET).expect("clock");
        };
        upload.write_all(&jpeg[..jpeg.len() - 8])?;
        assert!(writes.observe(Path::new(""), Ok(data.clone())));
        let partial = Stamp::read(&file)?;
        assert!(!writes.ready(name, partial, false, &file));
        age(&mut writes);
        assert!(!writes.ready(name, partial, false, &file));
        upload.write_all(&jpeg[jpeg.len() - 8..])?;
        upload.write_all(b"trailing bytes")?;
        upload.as_file().set_len(jpeg.len() as u64 + 3)?;
        assert!(writes.observe(Path::new(""), Ok(data)));
        let complete = Stamp::read(&file)?;
        assert!(!writes.ready(name, complete, false, &file));
        assert_eq!(writes.next_poll(&mut 0), QUIET);
        age(&mut writes);
        assert!(writes.ready(name, complete, false, &file));
        Ok(())
    }

    #[test]
    fn polling_accepts_a_closed_webp_with_a_zero_tail() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let name = "400.webp";
        let path = root.path().join(name);
        let image = include_bytes!("../../tests/fixtures/400.webp");
        assert!(image.ends_with(&[0; 33]));
        std::fs::write(&path, image)?;
        let file = std::fs::File::open(path)?;
        let stamp = Stamp::read(&file)?;
        let mut writes = Writes::default();
        assert!(!writes.ready(name, stamp, false, &file));
        for samples in [1, 2] {
            writes.paths.get_mut().expect("events").insert(
                name.to_owned(),
                State::Sample {
                    stamp,
                    since: Instant::now().checked_sub(QUIET * samples).expect("clock"),
                },
            );
            assert_eq!(writes.next_poll(&mut 0), QUIET);
            assert_eq!(writes.ready(name, stamp, false, &file), samples == 2);
        }
        Ok(())
    }

    #[test]
    fn polling_requires_a_second_observation_and_restarts_on_change() -> std::io::Result<()> {
        use std::io::Write;
        let mut writes = Writes::default();
        let mut file = tempfile::tempfile()?;
        let name = "film/drop.jpg";
        let stamp = Stamp::read(&file)?;
        assert!(!writes.ready(name, stamp, false, &file));
        assert_eq!(writes.next_poll(&mut 0), QUIET);
        let age = |w: &mut Writes, s| {
            w.paths.get_mut().expect("events").insert(
                name.to_owned(),
                State::Sample {
                    stamp: s,
                    since: Instant::now().checked_sub(QUIET).expect("clock"),
                },
            );
        };
        age(&mut writes, stamp);
        let jpeg = include_bytes!("../../tests/fixtures/wide.jpeg");
        file.write_all(&jpeg[..264])?;
        let changed = Stamp::read(&file)?;
        assert!(!writes.ready(name, changed, false, &file));
        assert!(!writes.ready(name, changed, false, &file));
        age(&mut writes, changed);
        assert!(
            !writes.ready(name, changed, false, &file),
            "a quiet partial copy can have missed the watch registration"
        );
        file.write_all(&jpeg[264..])?;
        let complete = Stamp::read(&file)?;
        assert!(!writes.ready(name, complete, false, &file));
        age(&mut writes, complete);
        assert!(writes.ready(name, complete, false, &file));
        Ok(())
    }
}
