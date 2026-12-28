//! Offline only. Never forward settings diagnostics, file reports or errors.
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::{self, Config};
use crate::content::{Content, Diagnostic};
use crate::photos::{self, DirPhotos, Photos, QualityReport};
use crate::{StartupError, check_favicon, contact, environment_at, startup_at};

/// Check the configured site and all staged originals, without rendering or serving.
/// Returns 0 for no findings, 1 for review and 2 for incomplete checks.
///
/// # Errors
/// Returns an error if the summary cannot be written.
pub fn check_publication(app_root: &Path, mut out: impl Write) -> io::Result<u8> {
    let Ok(env) = environment_at(app_root) else {
        writeln!(
            out,
            "Settings incomplete. Check read access to .env and its parent folder."
        )?;
        return Ok(2);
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
    let status = match startup_at(&env, app_root) {
        Ok((cfg, content)) => {
            check_favicon(&cfg);
            let review = settings(&cfg, &content, warning.load(Ordering::Relaxed), &mut out)?;
            let mail = check_contact(&cfg, &mut out)?;
            u8::from(review || mail)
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
            writeln!(out, "Settings prevent startup. {action}")?;
            writeln!(
                out,
                "Contact and original protection unverified. Fix settings and retry."
            )?;
            2
        }
    };
    let root = config::photos_dir(&env, app_root);
    let quality = check_photos(&root, &mut out)?;
    let privacy = check_privacy(&root, &mut out)?;
    if quality != 0 || privacy != 0 {
        writeln!(
            out,
            "For file names, run check-quality or check-metadata privately on the Photos folder."
        )?;
    }
    let status = status.max(quality).max(privacy);
    let conclusion = match status {
        0 => "No issues found in these checks. Preview your site before sharing.",
        1 => "Review the findings before sharing.",
        _ => "Check incomplete. Resolve the gaps and run again before sharing.",
    };
    writeln!(out, "{conclusion}")?;
    out.flush()?;
    Ok(status)
}

fn settings(
    cfg: &Config,
    content: &Content,
    warning: bool,
    out: &mut impl Write,
) -> io::Result<bool> {
    let mut review = warning;
    if warning {
        writeln!(
            out,
            "Settings warning. Run darkroom check privately to see which settings were ignored."
        )?;
    }
    for diagnostic in &content.diagnostics {
        let action = match diagnostic {
            Diagnostic::NoKnownGalleries(_) => {
                "Check GALLERIES. No known IDs selected, so all are enabled."
            }
            Diagnostic::LegacyContentJs(_) => "Convert legacy content.js to content.json.",
            Diagnostic::AllGalleriesEmpty | Diagnostic::ContentJsonApplied(_) => continue,
        };
        writeln!(out, "Settings warning. {action}")?;
        review = true;
    }
    let model = &content.model;
    if model["name"]
        .as_str()
        .is_none_or(|v| matches!(v.trim(), "" | "[Your Name]"))
        || model["about"]["bio"] == config::DEFAULT_BIO
    {
        writeln!(
            out,
            "Advice. Replace sample text in your site name or About biography."
        )?;
        review = true;
    }
    if !has_gallery_photos(cfg, content) {
        writeln!(
            out,
            "Galleries look empty. Put photos directly in enabled gallery folders or check GALLERIES."
        )?;
        review = true;
    }
    if !review {
        writeln!(out, "Site settings accepted.")?;
    }
    let copies = cfg.appearance.copies()?;
    if copies.protected() {
        let kind = if copies == crate::appearance::Copies::Unmarked {
            "unmarked"
        } else {
            "watermarked"
        };
        writeln!(
            out,
            "At startup these settings would protect originals. Visitors can still copy displayed photos, including {kind} zoom copies. Previous downloads cannot be revoked."
        )?;
    } else {
        writeln!(
            out,
            "At startup these settings would make originals and their metadata public. Keep private files out of Photos."
        )?;
    }
    writeln!(
        out,
        "This check cannot verify protection on a running site. Restart Darkroom after changing protection settings."
    )?;
    if cfg.show_exif || cfg.show_photo_captions {
        writeln!(
            out,
            "Review embedded photo details enabled for public display."
        )?;
    }
    Ok(review)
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

fn check_contact(cfg: &Config, out: &mut impl Write) -> io::Result<bool> {
    let mail = &cfg.mail;
    if mail.user.is_empty() && mail.password.is_empty() && cfg.contact_to.is_empty() {
        writeln!(out, "Contact off (optional).")?;
    } else if !contact::has_mail_settings(cfg) {
        writeln!(
            out,
            "Contact off. Check CONTACT_TO, GMAIL_USER and GMAIL_APP_PASSWORD or clear all three."
        )?;
        return Ok(true);
    } else if mail.port == 0 || url::Host::parse(&mail.host).is_err() || !mail.secure {
        writeln!(
            out,
            "Contact needs review. Check SMTP_HOST and SMTP_PORT and enable SMTP_SECURE for encrypted mail."
        )?;
        return Ok(true);
    } else {
        writeln!(out, "Contact settings present. Delivery not tested.")?;
    }
    Ok(false)
}

fn check_photos(root: &Path, out: &mut impl Write) -> io::Result<u8> {
    let Ok(report) = photos::quality_report(root, io::sink()) else {
        writeln!(
            out,
            "Photo check incomplete. Check the Photos mapping and folder permissions."
        )?;
        return Ok(2);
    };
    if report == QualityReport::default() {
        writeln!(
            out,
            "No photos found. Check the Photos mapping and file extensions."
        )?;
        return Ok(2);
    }
    writeln!(out, "Photo quality — {} inspected.", report.inspected)?;
    if report.small > 0 {
        writeln!(
            out,
            "Advice for small photos ({}). For sharper images try at least 800 px on the long edge.",
            report.small
        )?;
    }
    if report.unreadable > 0 {
        writeln!(
            out,
            "{} unreadable or corrupt. Check permissions or export fresh copies.",
            report.unreadable
        )?;
    }
    if report.unsupported > 0 {
        writeln!(
            out,
            "{} unsupported or mismatched. Export as JPEG, PNG or WebP.",
            report.unsupported
        )?;
    }
    if report.incomplete > 0 {
        writeln!(
            out,
            "{} incomplete. Finish copying and check access and inspection limits.",
            report.incomplete
        )?;
    }
    Ok(report.status())
}

fn check_privacy(root: &Path, out: &mut impl Write) -> io::Result<u8> {
    let Ok(report) = photos::metadata_report(root, io::sink()) else {
        writeln!(
            out,
            "Privacy check incomplete. Check the Photos mapping and folder permissions."
        )?;
        return Ok(2);
    };
    writeln!(
        out,
        "Metadata — {} inspected, {} flagged.",
        report.checked, report.flagged
    )?;
    if report.flagged > 0 {
        writeln!(
            out,
            "Review metadata and remove private fields from exported copies."
        )?;
    }
    if report.incomplete > 0 {
        writeln!(
            out,
            "Privacy check incomplete. Review skipped entries separately ({}).",
            report.incomplete
        )?;
        return Ok(2);
    }
    if report.checked == 0 {
        writeln!(out, "Privacy check incomplete. No originals found.")?;
        return Ok(2);
    }
    Ok(u8::from(report.flagged > 0))
}
