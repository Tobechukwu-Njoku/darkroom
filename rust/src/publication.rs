//! Offline only. Keep paths separate from the summary and HTML report.
mod descriptions;
mod html;

use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::appearance::Copies;
use crate::config::{self, Config};
use crate::content::{Content, Diagnostic};
use crate::photos::{self, DirPhotos, Photos, QualityReport};
use crate::{StartupError, check_favicon, contact, environment_at, startup_at};
use descriptions::Descriptions;

#[derive(Default)]
struct Report {
    summary: Vec<String>,
    problems: Vec<String>,
    gaps: Vec<String>,
    review: Vec<String>,
    advice: Vec<String>,
    photo_findings: bool,
}

impl Report {
    fn outcome(&self) -> (u8, &'static str) {
        if !self.gaps.is_empty() {
            (
                2,
                "Check incomplete. Resolve the gaps and run again before sharing.",
            )
        } else if !self.problems.is_empty() || !self.review.is_empty() || !self.advice.is_empty() {
            (1, "Review the findings before sharing.")
        } else {
            (
                0,
                "No issues found in these checks. Preview your site before sharing.",
            )
        }
    }

    fn actions(&self) -> impl Iterator<Item = (&'static str, &[String])> {
        [
            ("Fix confirmed problems", self.problems.as_slice()),
            ("Finish incomplete checks", &self.gaps),
            ("Review before sharing", &self.review),
            ("Advice", &self.advice),
        ]
        .into_iter()
        .filter(|(_, actions)| !actions.is_empty())
    }

    fn follow_up(&self) -> Option<&'static str> {
        self.photo_findings.then_some(
            "For file names, run check-quality or check-metadata privately on the Photos folder.",
        )
    }
}

/// Check the configured site and all staged originals, without rendering or serving.
/// Returns 0 for no findings, 1 for review and 2 for incomplete checks.
///
/// # Errors
/// Returns an error if the summary cannot be written.
pub fn check_publication(app_root: &Path, out: impl Write) -> io::Result<u8> {
    write_text(app_root, out, false)
}

/// Like [`check_publication`], appending private relative paths grouped by identical content.
///
/// # Errors
/// Returns an error if the report cannot be written.
pub fn check_publication_with_duplicates(app_root: &Path, out: impl Write) -> io::Result<u8> {
    write_text(app_root, out, true)
}

fn write_text(app_root: &Path, mut out: impl Write, private_paths: bool) -> io::Result<u8> {
    let (report, groups) = inspect(app_root)?;
    let (status, conclusion) = report.outcome();
    writeln!(out, "Portfolio health (offline) — {conclusion}")?;
    for line in &report.summary {
        writeln!(out, "{line}")?;
    }
    for (heading, actions) in report.actions() {
        writeln!(out, "\n{heading}")?;
        for action in actions {
            writeln!(out, "- {action}")?;
        }
    }
    if let Some(note) = report.follow_up() {
        writeln!(out, "\n{note}")?;
    }
    if private_paths && !groups.is_empty() {
        writeln!(out, "\nPrivate duplicate paths (relative to Photos)")?;
        for (i, group) in groups.iter().enumerate() {
            writeln!(out, "Group {} ({} files)", i + 1, group.len())?;
            for path in group {
                writeln!(out, "  {path:?}")?;
            }
        }
    }
    out.flush()?;
    Ok(status)
}

/// Write a standalone HTML document with the same findings and exit codes as [`check_publication`].
///
/// # Errors
/// Returns an error if the report cannot be written.
pub fn check_publication_html(app_root: &Path, mut out: impl Write) -> io::Result<u8> {
    let (report, _) = inspect(app_root)?;
    let (status, conclusion) = report.outcome();
    let document = html::document(&report, status, conclusion).into_string();
    writeln!(out, "{document}")?;
    out.flush()?;
    Ok(status)
}

fn inspect(app_root: &Path) -> io::Result<(Report, Vec<Vec<String>>)> {
    let mut report = Report::default();
    let Ok(env) = environment_at(app_root) else {
        report
            .gaps
            .push("Settings incomplete. Check read access to .env and its parent folder.".into());
        return Ok((report, Vec::new()));
    };

    // Some optional settings fall back with a warning. Keep just that signal,
    // even if a decoder or a future diagnostic includes private input.
    let warning = Arc::new(AtomicBool::new(false));
    let flag = warning.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || {
            flag.store(true, Ordering::Relaxed);
            io::sink()
        })
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let site = startup_at(&env, app_root);
    let (protected, read_captions, mut descriptions) = match &site {
        Ok((cfg, content)) => {
            check_favicon(cfg);
            settings(cfg, content, warning.load(Ordering::Relaxed), &mut report);
            check_contact(cfg, &mut report);
            (
                delivery(cfg, &mut report)?,
                cfg.show_photo_captions,
                Some(Descriptions::new(content, &cfg.appearance.photo_text)),
            )
        }
        Err(error) => {
            let action = match error {
                StartupError::Mail(_) => "Correct SMTP_PORT or clear it for the default.",
                StartupError::Content { .. } => {
                    "Check content.json syntax, fields and read access."
                }
                StartupError::Appearance(_) => {
                    "Check appearance.json, watermark.png and PROTECT_ORIGINALS."
                }
            };
            report
                .problems
                .push(format!("Settings prevent startup. {action}"));
            report.gaps.push(
                "Contact and original protection unverified. Fix settings and run again to check gallery descriptions too.".into(),
            );
            (false, false, None)
        }
    };
    let root = config::photos_dir(&env, app_root);
    let mut captions = photos::CaptionIndex::new();
    check_privacy(&root, read_captions.then_some(&mut captions), &mut report);
    let mut unavailable = 0;
    let mut duplicates = photos::Duplicates::default();
    let quality = photos::quality_report(&root, io::sink(), Some(&mut duplicates), |path| {
        if protected
            && path.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("gif") || ext.eq_ignore_ascii_case("avif")
            })
        {
            unavailable += 1;
        } else if let Some(check) = &mut descriptions {
            check.inspect(path, captions.get(path));
        }
    });
    let groups = check_duplicates(duplicates, &quality, &mut report);
    check_photos(quality, unavailable, &mut report);
    if let Some(check) = descriptions {
        check.report(&mut report);
    }
    Ok((report, groups))
}

fn check_duplicates(
    duplicates: photos::Duplicates,
    quality: &io::Result<QualityReport>,
    report: &mut Report,
) -> Vec<Vec<String>> {
    let checked = duplicates.checked;
    if duplicates.incomplete
        || !matches!(quality, Ok(q) if q.inspected > 0 && q.unreadable == 0 && q.unsupported == 0 && q.incomplete == 0)
    {
        report.gaps.push(
            "Duplicate check incomplete. Only verified photos count. Check access, finish copying, fix failed exports or check smaller batches.".into(),
        );
    }
    let groups = duplicates.groups();
    let files: usize = groups.iter().map(Vec::len).sum();
    report.summary.push(format!(
        "Exact duplicates — Photos checked: {checked}. Groups: {}. Photos in groups: {files}. Extra copies: {}.",
        groups.len(),
        files - groups.len()
    ));
    if !groups.is_empty() {
        report.review.push(
            "Check whether repeated photos are intentional. Run check-publication --duplicates privately to see matching file names. Moving a photo can break links.".into(),
        );
    }
    groups
}

fn check_privacy(root: &Path, captions: Option<&mut photos::CaptionIndex>, report: &mut Report) {
    let Ok(data) = photos::metadata_report(root, io::sink(), captions) else {
        report.photo_findings = true;
        report.gaps.push(
            "Privacy check incomplete. Check the Photos mapping and folder permissions.".into(),
        );
        return;
    };
    report.photo_findings = data.flagged > 0 || data.incomplete > 0 || data.checked == 0;
    report.summary.push(format!(
        "Metadata — {} inspected, {} flagged.",
        data.checked, data.flagged
    ));
    if data.gps > 0 {
        report.review.push(format!(
            "Originals with GPS metadata: {}. Check for private locations and turn off location data when exporting.",
            data.gps
        ));
    }
    if data.flagged > 0 {
        report.review.push(
            "Review metadata and remove private fields from exported copies. Flags can include dates, credits and text.".into(),
        );
    }
    if data.incomplete > 0 {
        report.gaps.push(format!(
            "Privacy check incomplete. Review skipped entries separately ({}). Check hidden files, sidecars and unsupported formats.",
            data.incomplete
        ));
    } else if data.checked == 0 {
        report
            .gaps
            .push("Privacy check incomplete. No originals found.".into());
    }
}

fn settings(cfg: &Config, content: &Content, warning: bool, report: &mut Report) {
    if warning {
        report.review.push(
            "Settings warning. Run darkroom check privately to see which settings were ignored."
                .into(),
        );
    }
    for diagnostic in &content.diagnostics {
        let action = match diagnostic {
            Diagnostic::NoKnownGalleries(_) => {
                "Check GALLERIES. No known IDs selected, so all are enabled."
            }
            Diagnostic::LegacyContentJs(_) => "Convert legacy content.js to content.json.",
            Diagnostic::AllGalleriesEmpty | Diagnostic::ContentJsonApplied(_) => continue,
        };
        report.review.push(format!("Settings warning. {action}"));
    }
    let model = &content.model;
    if model["name"]
        .as_str()
        .is_none_or(|v| matches!(v.trim(), "" | "[Your Name]"))
        || model["about"]["bio"] == config::DEFAULT_BIO
    {
        report.advice.push(
            "Replace sample text in your site name or About biography (SITE_NAME and ABOUT_BIO)."
                .into(),
        );
    }
    if !has_gallery_photos(cfg, content) {
        report.review.push(
            "Galleries look empty. Put photos directly in enabled gallery folders or check GALLERIES.".into(),
        );
    }
    if report.review.is_empty() && report.advice.is_empty() {
        report.summary.push("Site settings accepted.".into());
    }
}

fn delivery(cfg: &Config, report: &mut Report) -> io::Result<bool> {
    let copies = cfg.appearance.copies()?;
    if copies.protected() {
        let kind = if copies == Copies::Unmarked {
            "unmarked"
        } else {
            "watermarked"
        };
        report.summary.push(format!(
            "At startup these settings would protect originals. Visitors can still copy displayed photos, including {kind} zoom copies. Previous downloads cannot be revoked."
        ));
        report.summary.push(
            "Only display copies without embedded metadata are served. Photos wait for processing and filenames remain public.".into(),
        );
    } else {
        report.summary.push(
            "At startup these settings would make originals and their metadata public. A watermark alone does not protect originals. Keep private files out of Photos. To share copies without a watermark, set PROTECT_ORIGINALS=unmarked before publishing.".into(),
        );
    }
    report.summary.push(
        "This check cannot verify protection on a running site. Restart Darkroom after changing protection settings.".into(),
    );
    if cfg.show_exif || cfg.show_photo_captions {
        report.summary.push(
            "Review embedded photo details enabled for public display. Captions or camera settings can appear even with original protection.".into(),
        );
    }
    Ok(copies.protected())
}

// As in the settings check, use the preliminary folder list. A curated
// entry is a candidate only. This does not verify links or build the cache.
fn has_gallery_photos(cfg: &Config, content: &Content) -> bool {
    let photos = DirPhotos::new(&cfg.photos_dir);
    let auto = content.model["autoScanFolders"] == true;
    content.model["categories"]
        .as_array()
        .is_some_and(|categories| {
            categories.iter().any(|category| {
                let id = category["id"].as_str().unwrap_or_default();
                let folder = content.folders.get(id).map_or(id, String::as_str);
                category["photos"]
                    .as_array()
                    .is_some_and(|items| items.iter().any(|photo| photo["placeholder"] != true))
                    || (auto && !photos.images_in(folder).is_empty())
            })
        })
}

fn check_contact(cfg: &Config, report: &mut Report) {
    let mail = &cfg.mail;
    if mail.user.is_empty() && mail.password.is_empty() && cfg.contact_to.is_empty() {
        report.summary.push("Contact off (optional).".into());
    } else if !contact::has_mail_settings(cfg) {
        report.problems.push(
            "Contact off. Check CONTACT_TO, GMAIL_USER and GMAIL_APP_PASSWORD or clear all three."
                .into(),
        );
    } else if mail.port == 0 || url::Host::parse(&mail.host).is_err() || !mail.secure {
        report.review.push(
            "Contact needs review. Check SMTP_HOST and SMTP_PORT and enable SMTP_SECURE for encrypted mail.".into(),
        );
    } else {
        report
            .summary
            .push("Contact settings present. Delivery not tested.".into());
    }
}

fn check_photos(quality: io::Result<QualityReport>, unavailable: usize, report: &mut Report) {
    let Ok(data) = quality else {
        report.photo_findings = true;
        report.gaps.push(
            "Photo check incomplete. Check the Photos mapping and folder permissions.".into(),
        );
        return;
    };
    if data == QualityReport::default() {
        report.photo_findings = true;
        report
            .gaps
            .push("No photos found. Check the Photos mapping and file extensions.".into());
        return;
    }
    report.photo_findings |= data.status() != 0 || unavailable > 0;
    report
        .summary
        .push(format!("Photo quality — {} inspected.", data.inspected));
    if data.small > 0 {
        report.advice.push(format!(
            "Advice for small photos ({}). For sharper images try at least 800 px on the long edge.",
            data.small
        ));
    }
    if data.unreadable > 0 {
        report.problems.push(format!(
            "{} unreadable or corrupt. Check permissions or export fresh copies.",
            data.unreadable
        ));
    }
    if data.unsupported > 0 {
        report.problems.push(format!(
            "{} unsupported or mismatched. Export as JPEG, PNG or WebP.",
            data.unsupported
        ));
    }
    if unavailable > 0 {
        report.problems.push(format!(
            "{unavailable} GIF or AVIF files cannot be displayed with original protection. Export as JPEG, PNG or WebP."
        ));
    }
    if data.incomplete > 0 {
        report.gaps.push(format!(
            "{} incomplete. Finish copying and check access and inspection limits.",
            data.incomplete
        ));
    }
}
