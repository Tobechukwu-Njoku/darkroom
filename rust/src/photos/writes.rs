//! Keep write notifications separate from the published page generation.
//! The inotify callback only records events. File I/O stays on the scan worker.
use std::{
    collections::HashMap,
    path::Path,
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
    Writing,
    Complete,
    Sample {
        stamp: Stamp,
        since: Instant,
        writing: bool,
    },
}

#[derive(Default, Debug)]
pub(crate) struct Writes {
    paths: Mutex<HashMap<String, State>>,
    retry: AtomicBool,
    cache_busy: AtomicBool,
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
                if event.kind == close
                    || matches!(
                        event.kind,
                        EventKind::Modify(ModifyKind::Name(RenameMode::To))
                    )
                    || (matches!(
                        event.kind,
                        EventKind::Modify(ModifyKind::Name(RenameMode::Both))
                    ) && event.paths.last() == Some(path))
                {
                    paths.insert(name.to_owned(), State::Complete);
                } else if matches!(event.kind, EventKind::Modify(ModifyKind::Data(_))) {
                    paths.insert(name.to_owned(), State::Writing);
                }
            }
        }
        true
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
        let writing = match state {
            Some(State::Writing) => true,
            Some(State::Sample {
                stamp: previous,
                since,
                writing,
            }) if stamp == *previous => {
                if since.elapsed() >= QUIET {
                    // truncate(2) can send MODIFY alone. A stable stamp is
                    // insufficient when a writer paused after the header.
                    // Keep the sample until publication or a later event.
                    let check = *writing;
                    drop(paths);
                    return !check || super::metadata::complete(file, stamp.size);
                }
                self.retry.store(true, Ordering::Relaxed);
                return false;
            }
            Some(State::Sample {
                stamp: previous,
                writing,
                ..
            }) => *writing && stamp.same_file(*previous),
            _ => false,
        };
        paths.insert(
            path.to_owned(),
            State::Sample {
                stamp,
                since: Instant::now(),
                writing,
            },
        );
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
            let Some(State::Sample {
                since,
                writing: true,
                ..
            }) = writes.paths.get_mut().expect("events").get_mut(name)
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
    fn polling_requires_a_second_observation_and_restarts_on_change() -> std::io::Result<()> {
        let mut writes = Writes::default();
        let file = tempfile::tempfile()?;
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
                    writing: false,
                },
            );
        };
        age(&mut writes, stamp);
        file.set_len(123)?;
        let changed = Stamp::read(&file)?;
        assert!(!writes.ready(name, changed, false, &file));
        assert!(!writes.ready(name, changed, false, &file));
        age(&mut writes, changed);
        assert!(writes.ready(name, changed, false, &file));
        Ok(())
    }
}
