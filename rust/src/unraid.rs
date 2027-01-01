//! Read-only comparison of one private Docker Manager template with this build.
mod mappings;

use std::collections::BTreeSet;
use std::io::{self, Read, Write};

use roxmltree::{Document, Node, ParsingOptions};

use crate::config::{PublicUrl, smtp_port, social_url};
use crate::jsenv::{Env, js_trim};
use crate::vars;

const SHIPPED: &str = include_str!("../../unraid/Darkroom.xml");
const LIMIT: usize = 512 * 1024;

// Only static guidance, registry names and Config ordinals may cross this boundary.
// In particular, never use the input's names, targets, defaults or XML errors as labels.
#[derive(Default)]
struct Report {
    findings: Vec<(&'static str, usize, &'static str, &'static str)>,
    missing: Vec<&'static str>,
    errors: usize,
    index: usize,
}

impl Report {
    fn error(&mut self, key: &'static str, advice: &'static str) {
        self.errors += 1;
        self.findings.push(("Error", self.index, key, advice));
    }

    fn review(&mut self, key: &'static str, advice: &'static str) {
        self.findings.push(("Review", self.index, key, advice));
    }

    fn note(&mut self, key: &'static str, advice: &'static str) {
        self.findings.push(("Note", self.index, key, advice));
    }

    fn write(&self, mut out: impl Write) -> io::Result<u8> {
        for (level, index, key, advice) in &self.findings {
            write!(out, "{level}  ")?;
            if *index > 0 {
                write!(out, "Config #{index}  ")?;
            }
            writeln!(out, "{key}  {advice}")?;
        }
        if !self.missing.is_empty() {
            writeln!(
                out,
                "Optional variables missing (add only as needed in Advanced View)"
            )?;
            writeln!(out, "{}", self.missing.join(", "))?;
        }
        writeln!(
            out,
            "Template errors: {}. Verify files and protection separately before publishing.",
            self.errors
        )?;
        Ok(u8::from(self.errors != 0))
    }
}

/// Read one saved UTF-8 template from standard input without consulting the running site.
/// Returns 0 for no errors, 1 for conflicts and 2 for unusable input.
///
/// # Errors
/// Returns an error on input or report I/O failure.
pub fn check_unraid(input: impl Read, mut out: impl Write) -> io::Result<u8> {
    let mut bytes = Vec::new();
    let size = input.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if size > LIMIT {
        writeln!(out, "Supply one saved Unraid template up to 512 KiB.")?;
        return Ok(2);
    }
    let options = ParsingOptions {
        allow_dtd: false,
        entity_resolver: None,
        nodes_limit: 8192,
    };
    let saved = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|xml| Document::parse_with_options(xml, options).ok())
        .filter(valid_template);
    let Some(saved) = saved else {
        writeln!(
            out,
            "Supply one valid UTF-8 Unraid Container XML with direct Config entries and no DTD or external resources."
        )?;
        return Ok(2);
    };
    let Ok(shipped) = Document::parse(SHIPPED) else {
        writeln!(out, "Cannot load the built-in Unraid template.")?;
        return Ok(2);
    };
    compare(saved.root_element(), shipped.root_element()).write(out)
}

fn valid_template(doc: &Document<'_>) -> bool {
    let root = doc.root_element();
    root.has_tag_name("Container")
        && root.children().any(|n| n.has_tag_name("Config"))
        && doc.descendants().all(|n| {
            !n.is_pi()
                && n.tag_name().namespace().is_none()
                && (!n.has_tag_name("Config")
                    || (n.parent() == Some(root) && n.children().all(|c| !c.is_element())))
        })
}

fn field<'a>(root: Node<'a, '_>, name: &str) -> &'a str {
    root.children()
        .find(|n| n.has_tag_name(name))
        .and_then(|n| n.text())
        .unwrap_or("")
        .trim()
}

// Docker Manager substitutes the *whole* Default on an empty body, including pipes.
// A literal zero is a selection. Comments and CDATA can split text across nodes.
fn value(config: Node<'_, '_>) -> String {
    let text: String = config
        .children()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect();
    if text.is_empty() {
        config.attribute("Default").unwrap_or("").to_owned()
    } else {
        text
    }
}

fn check_metadata(report: &mut Report, root: Node<'_, '_>) {
    let image = field(root, "Repository").to_ascii_lowercase();
    let source = field(root, "TemplateURL").to_ascii_lowercase();
    if image.contains("net-portfolios")
        || image.ends_with(":node-final")
        || source.contains("net-portfolios")
    {
        report.review("Legacy template", "Back up your settings. Read Upgrading from Node, update the image and use the current template URL before choosing inherit.");
    }
    if !field(root, "Shell").is_empty() {
        report.review(
            "Shell",
            "Remove legacy shell commands. This image has no shell.",
        );
    }
    if !field(root, "ExtraParams").is_empty() || !field(root, "PostArgs").is_empty() {
        report.review(
            "Extra arguments",
            "Check for duplicate settings or mounts manually. Extra arguments are not interpreted.",
        );
    }
}

fn compare(root: Node<'_, '_>, shipped: Node<'_, '_>) -> Report {
    let mut report = Report::default();
    check_metadata(&mut report, root);
    let galleries = crate::content::default_gallery_ids();
    let mut env = Env::empty();
    let mut mappings = mappings::Mappings::default();
    let mut seen = BTreeSet::new();
    for (index, entry) in root
        .children()
        .filter(|n| n.has_tag_name("Config"))
        .enumerate()
    {
        report.index = index + 1;
        let target = entry.attribute("Target").unwrap_or("");
        let kind = entry.attribute("Type").unwrap_or("");
        if target.trim().is_empty() {
            report.error(
                "Target",
                "Set the container target or remove the empty entry.",
            );
            continue;
        }
        let reference = shipped
            .children()
            .find(|n| n.attribute("Target") == Some(target));
        if reference.is_some_and(|n| n.attribute("Type") != Some(kind)) {
            report.error(
                "Type",
                "Use the entry type from the shipped template for this target.",
            );
            continue;
        }
        if kind == "Variable" {
            if !seen.insert(target) {
                report.error("Variable", "Duplicate target. Keep only one definition.");
            }
            let Some(var) = vars::find(target) else {
                report.review(
                    "Variable",
                    "Unknown or obsolete target. Compare with Settings and remove it if unused.",
                );
                continue;
            };
            if var.name.contains("<ID>")
                && !galleries
                    .iter()
                    .any(|id| target == var.name.replace("<ID>", &id.to_ascii_uppercase()))
            {
                report.review(var.name, "Use an uppercase built-in gallery ID.");
            }
            let selected = value(entry);
            if let Some(reference) = reference {
                check_choices(&mut report, var.name, entry, reference, &selected);
            }
            env.set(target, selected);
        } else if vars::find(target).is_some() {
            report.error("Type", "Use Variable for a Darkroom environment setting.");
        } else {
            mappings.add(
                &mut report,
                kind,
                target,
                entry.attribute("Mode").unwrap_or(""),
                &value(entry),
            );
        }
    }
    report.index = 0;
    for entry in shipped
        .children()
        .filter(|n| n.attribute("Type") == Some("Variable"))
    {
        if let Some(var) = entry.attribute("Target").and_then(vars::find)
            && !env.has(var.name)
        {
            if entry.attribute("Required") == Some("true") {
                report.error(
                    var.name,
                    "Add this required variable from the shipped template.",
                );
            } else {
                report.missing.push(var.name);
            }
        }
    }
    let config = mappings.check(&mut report, &env, root);
    check_settings(&mut report, &env, &galleries);
    check_protection(&mut report, &env, config);
    report
}

fn check_choices(
    report: &mut Report,
    key: &'static str,
    saved: Node<'_, '_>,
    reference: Node<'_, '_>,
    selected: &str,
) {
    if reference.attribute("Mask") == Some("true") && saved.attribute("Mask") != Some("true") {
        report.review(
            key,
            "Restore masking in Advanced View and keep the template private.",
        );
    }
    let choices = reference.attribute("Default").unwrap_or("");
    if !choices.contains('|') {
        return;
    }
    if saved.attribute("Default") != Some(choices) {
        report.review(
            key,
            "Dropdown differs from this build. Refresh its choices from the shipped template.",
        );
    }
    if selected.is_empty() && (choices.starts_with("inherit|") || key == "ENCODE_CONCURRENCY") {
        return;
    }
    if !choices.split('|').any(|choice| choice == selected) {
        report.error(
            key,
            "Select one current dropdown option. A blank selection can pass the entire list.",
        );
    } else if choices.starts_with("inherit|") && selected != "inherit" && key != "PROTECT_ORIGINALS"
    {
        report.note(
            key,
            "Overrides appearance.json. Select inherit to follow the file.",
        );
    }
}

fn check_protection(report: &mut Report, env: &Env, config: bool) {
    let key = "PROTECT_ORIGINALS";
    // Only the exact raw sentinel inherits. Appearance normalises other
    // values afterwards, so padded or uppercase variants fail startup.
    let raw = env.raw(key).filter(|&raw| raw != "inherit").unwrap_or("");
    let protection = js_trim(raw).to_ascii_lowercase();
    match protection.as_str() {
        "false" => report.review(key, "Overrides file protection and makes originals public. Select inherit to follow the file or choose a protected mode."),
        "true" if !config => report.error(key, "Map Config with a readable, visible watermark.png before startup."),
        "true" => report.note(key, "Overrides appearance.json. Check that Config contains a readable, visible watermark.png."),
        "unmarked" => report.note(key, "Overrides file protection and suppresses the visible mark. Select inherit to follow the file."),
        "" => report.note(key, "With inherit or no override, verify appearance.json in Config. Without file protection originals are public."),
        _ => report.note(key, "Choose inherit, true, unmarked or false explicitly. An invalid protection override prevents startup."),
    }
    if env.exact_true_dialect("DOWNLOADS") {
        if !config {
            report.review(
                "DOWNLOADS",
                "Map Config with downloads.json or disable selective downloads.",
            );
        }
        if matches!(protection.as_str(), "true" | "unmarked") {
            report.note(
                "DOWNLOADS",
                "Protection limits original selections to web copies.",
            );
        } else {
            report.note("DOWNLOADS", "Verify downloads.json. Protection or a watermark limits downloads to web copies. Original files include metadata.");
        }
    }
}

fn check_settings(report: &mut Report, env: &Env, galleries: &[&str]) {
    let ids = env.get_or_empty("GALLERIES");
    if !ids.is_empty()
        && !ids.eq_ignore_ascii_case("auto")
        && ids
            .split(',')
            .any(|id| !galleries.contains(&js_trim(id).to_ascii_lowercase().as_str()))
    {
        report.error(
            "GALLERIES",
            "Use auto alone or a comma-separated list of built-in gallery IDs.",
        );
    }
    if env.get("ENCODE_CONCURRENCY", "profile") != "profile" {
        report.note(
            "ENCODE_CONCURRENCY",
            "Overrides RESOURCE_PROFILE. Select profile to use the resource setting.",
        );
    }
    if smtp_port(env.get("SMTP_PORT", "465")).is_err() {
        report.error("SMTP_PORT", "Use an integer from 0 through 65535.");
    }
    let mail = ["CONTACT_TO", "GMAIL_USER", "GMAIL_APP_PASSWORD"];
    if matches!(
        mail.iter()
            .filter(|key| !env.get_or_empty(key).is_empty())
            .count(),
        1 | 2
    ) {
        report.review(
            "Contact",
            "Complete all three contact settings privately or clear them to disable mail.",
        );
    }
    if !env.secure_dialect("SMTP_SECURE") {
        report.review(
            "SMTP_SECURE",
            "Enable implicit TLS before sending credentials outside isolated tests.",
        );
    }
    let url = env.get_or_empty("PUBLIC_URL");
    if !url.is_empty() && PublicUrl::parse(url).is_none() {
        report.error(
            "PUBLIC_URL",
            "Use an HTTP or HTTPS origin without credentials, path, query or fragment.",
        );
    }
    for var in vars::VARS {
        let raw = env.get_or_empty(var.name);
        if let Some(kind) = var.name.strip_prefix("SOCIAL_")
            && !raw.is_empty()
            && social_url(&kind.to_ascii_lowercase(), raw).is_none()
        {
            report.review(
                var.name,
                "Use a valid public email address or a full HTTP or HTTPS social URL.",
            );
        }
    }
    if let Some(list) = env.raw("TRUSTED_PROXIES") {
        if !js_trim(list).is_empty()
            && list
                .split(',')
                .any(|n| js_trim(n).parse::<ipnet::IpNet>().is_err())
        {
            report.error(
                "TRUSTED_PROXIES",
                "Use comma-separated CIDRs for immediate proxies. An invalid list trusts no peers.",
            );
        } else if js_trim(list).is_empty() && env.exact_true_dialect("TRUST_PROXY") {
            report.review(
                "TRUSTED_PROXIES",
                "An empty list trusts no peers. Specify your immediate proxy networks.",
            );
        }
    }
    for key in ["PUID", "PGID"] {
        if let Some(id) = env.raw(key)
            && (!id.bytes().all(|b| b.is_ascii_digit())
                || !id.parse::<u32>().is_ok_and(|n| n > 0 && n < u32::MAX))
        {
            report.review(key, "Use a positive numeric ID below 4294967295 for a root start. Non-root starts ignore this field.");
        }
    }
}
