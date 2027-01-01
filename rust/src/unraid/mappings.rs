//! Compare mappings lexically. No file, symlink or network lookups.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::{Env, Node, Report, field};
use crate::resolve_path;

#[derive(Default)]
pub(super) struct Mappings {
    // Container path to (host folder or volume, writable).
    paths: BTreeMap<PathBuf, (PathBuf, bool)>,
    tcp: BTreeSet<u16>,
    published: BTreeSet<u16>,
    has_port: bool,
}

fn port(raw: &str) -> Option<u16> {
    raw.parse().ok().filter(|p| *p > 0)
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

// An omitted variable keeps the image ENV. An explicitly blank one uses
// the server fallback relative to the container working directory.
fn directory(env: &Env, key: &str, image: &str, fallback: &str) -> PathBuf {
    let raw = if env.has(key) {
        env.get(key, fallback)
    } else {
        image
    };
    resolve_path(&Path::new("/app").join(raw))
}

impl Mappings {
    pub(super) fn add(
        &mut self,
        report: &mut Report,
        kind: &str,
        target: &str,
        mode: &str,
        host: &str,
    ) {
        match kind {
            "Port" => {
                self.has_port = true;
                let (Some(container), Some(published)) = (port(target), port(host)) else {
                    report.error(
                        "Port",
                        "Choose single host and container ports from 1 through 65535.",
                    );
                    return;
                };
                if mode != "tcp" {
                    report.review("Port", "Darkroom serves HTTP over TCP. Check the protocol.");
                } else if !self.tcp.insert(container) || !self.published.insert(published) {
                    report.error("Port", "Duplicate TCP mapping. Keep one binding per port.");
                }
            }
            "Path" => {
                if !Path::new(target).is_absolute() || host.trim().is_empty() {
                    report.error(
                        "Path",
                        "Use an absolute container path and supply a host folder or named volume.",
                    );
                    return;
                }
                let source = if Path::new(host).is_absolute() {
                    resolve_path(Path::new(host))
                } else if !host.contains('/') && !host.starts_with('.') {
                    PathBuf::from(host)
                } else {
                    report.error("Path", "Use an absolute host path or named volume.");
                    return;
                };
                let writable = match mode.split(',').next() {
                    Some("rw") => true,
                    Some("ro") => false,
                    _ => {
                        report.error(
                            "Path",
                            "Choose read-only for Photos and Config, read/write for Photo Cache.",
                        );
                        return;
                    }
                };
                if self
                    .paths
                    .insert(resolve_path(Path::new(target)), (source, writable))
                    .is_some()
                {
                    report.error(
                        "Path",
                        "Duplicate container target. Keep one mount per folder.",
                    );
                }
            }
            _ => report.review(
                "Type",
                "Check the entry type against Path, Port and Variable in the current template.",
            ),
        }
    }

    pub(super) fn check(&self, report: &mut Report, env: &Env, root: Node<'_, '_>) -> bool {
        self.check_ports(report, env, root);
        let photos = directory(env, "PHOTOS_DIR", "/photos", "photos");
        let cache = directory(env, "CACHE_DIR", "/app/.cache", ".cache");
        let config = directory(env, "CONFIG_DIR", "/config", "config");
        let roots = [
            ("PHOTOS_DIR", &photos),
            ("CACHE_DIR", &cache),
            ("CONFIG_DIR", &config),
        ];

        // Darkroom still reads these directories when a mount is missing.
        for (i, (key, path)) in roots.into_iter().enumerate() {
            if roots[..i].iter().any(|(_, other)| overlaps(path, other)) {
                report.error(key, "Overlapping mappings. Keep Photos, Photo Cache and Config in separate, non-nested container folders.");
            }
        }

        for (key, path) in roots {
            let Some((source, writable)) = self.paths.get(path) else {
                if key == "PHOTOS_DIR" && self.paths.keys().any(|target| target.starts_with(path)) {
                    // Individual galleries can supply the whole library.
                    continue;
                }
                match key {
                    "CONFIG_DIR" => report.note(key, "Optional Config mapping missing. Map it read-only to use appearance.json, watermark.png or downloads.json."),
                    "CACHE_DIR" => report.review(key, "Map a dedicated writable Photo Cache for persistence."),
                    _ => report.review(key, "Map Photos read-only to the photo directory to display your own files."),
                }
                if env.has(key) {
                    report.error(
                        key,
                        "Match the override to its container mount or remove the override.",
                    );
                }
                continue;
            };
            if key == "CACHE_DIR" && !writable {
                report.error(key, "Make Photo Cache writable by the container user.");
            } else if key != "CACHE_DIR" && *writable {
                report.review(key, "Use a read-only mount for this folder.");
            }
            // A gallery can be mounted separately, including on a site with
            // no top-level Photos mount. Compare its source as well.
            if key != "PHOTOS_DIR"
                && self.paths.iter().any(|(target, (host, _))| {
                    target != path && target.starts_with(&photos) && overlaps(source, host)
                })
            {
                report.error(key, "Overlapping mappings. Keep this host folder, its parents and its contents out of all Photos mounts.");
            }
            if key == "CONFIG_DIR"
                && config != cache
                && self
                    .paths
                    .get(&cache)
                    .is_some_and(|(host, _)| overlaps(source, host))
            {
                report.error(key, "Overlapping mappings. Use separate, non-nested host folders for Config and Photo Cache.");
            }
        }
        if self
            .paths
            .keys()
            .any(|target| !target.starts_with(&photos) && target != &cache && target != &config)
        {
            report.review("Path", "Extra or obsolete mount. Check the container target against PHOTOS_DIR, CONFIG_DIR and CACHE_DIR.");
        }
        self.paths.contains_key(&config)
    }

    fn check_ports(&self, report: &mut Report, env: &Env, root: Node<'_, '_>) {
        let Some(listen) = port(env.get("PORT", "8080")) else {
            report.error("PORT", "Use a fixed container port from 1 through 65535.");
            return;
        };
        if !self.has_port {
            if field(root, "Network").eq_ignore_ascii_case("bridge") {
                report.review(
                    "Port",
                    "Map the TCP listener if you need access from the host.",
                );
            }
        } else if !self.tcp.contains(&listen) {
            report.error("Port", "Match the TCP container target to PORT (8080 by default). The host port can differ.");
        }
        if let Some((_, token)) = field(root, "WebUI").split_once("[PORT:")
            && token.split_once(']').and_then(|(n, _)| port(n)) != Some(listen)
        {
            report.review(
                "WebUI",
                "Match the WebUI port token to the container listener.",
            );
        }
    }
}
