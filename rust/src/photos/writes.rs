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
    Sample(Stamp, Instant),
}

#[derive(Default, Debug)]
pub(crate) struct Writes {
    paths: Mutex<HashMap<String, State>>,
    retry: AtomicBool,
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
            if event.kind.is_remove()
                || matches!(
                    event.kind,
                    EventKind::Modify(ModifyKind::Name(RenameMode::From))
                )
            {
                paths.remove(name);
            } else if is_image(name) {
                if event.kind == close
                    || matches!(
                        event.kind,
                        EventKind::Modify(ModifyKind::Name(RenameMode::To))
                    )
                {
                    paths.insert(name.to_owned(), State::Complete);
                } else if matches!(event.kind, EventKind::Modify(ModifyKind::Data(_))) {
                    paths.insert(name.to_owned(), State::Writing);
                } else if event.kind.is_create() {
                    paths.remove(name);
                }
            }
        }
        true
    }

    pub(super) fn ready(&self, path: &str, stamp: Stamp, known: bool) -> bool {
        let mut paths = self.paths.lock().expect("write events");
        match paths.get(path) {
            Some(State::Writing) => return false,
            Some(State::Complete) => (),
            _ if known => (),
            Some(State::Sample(previous, since)) if *previous == stamp => {
                if since.elapsed() < QUIET {
                    self.retry.store(true, Ordering::Relaxed);
                    return false;
                }
            }
            _ => {
                // No completion signal (e.g. a bind mount or a new watch).
                // Require two observations at least one quiet interval apart.
                paths.insert(path.to_owned(), State::Sample(stamp, Instant::now()));
                self.retry.store(true, Ordering::Relaxed);
                return false;
            }
        }
        paths.remove(path);
        true
    }

    pub(crate) fn next_poll(&self) -> Duration {
        if self.retry.swap(false, Ordering::Relaxed) {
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
    fn polling_requires_a_second_observation_and_restarts_on_change() -> std::io::Result<()> {
        let mut writes = Writes::default();
        let file = tempfile::tempfile()?;
        let name = "film/drop.jpg";
        let stamp = Stamp::read(&file)?;
        assert!(!writes.ready(name, stamp, false));
        assert_eq!(writes.next_poll(), QUIET);
        let age = |w: &mut Writes, s| {
            w.paths.get_mut().expect("events").insert(
                name.to_owned(),
                State::Sample(s, Instant::now().checked_sub(QUIET).expect("clock")),
            );
        };
        age(&mut writes, stamp);
        file.set_len(123)?;
        let changed = Stamp::read(&file)?;
        assert!(!writes.ready(name, changed, false));
        assert!(!writes.ready(name, changed, false));
        age(&mut writes, changed);
        assert!(writes.ready(name, changed, false));
        Ok(())
    }
}
