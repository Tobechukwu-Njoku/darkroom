//! All templates are synthetic or the public template embedded in the build.
use std::fs;
use std::process::{Command, Stdio};

const CURRENT: &str = include_str!("../../unraid/Darkroom.xml");

fn run(xml: &[u8], status: i32, args: &[&str]) -> String {
    let dir = tempfile::tempdir().expect("private scratch");
    // Startup would fail if the command tried to load this site.
    fs::create_dir(dir.path().join(".env")).expect("unreadable as a file");
    let path = dir.path().join("PRIVATE.xml");
    fs::write(&path, xml).expect("fixture");
    let output = Command::new(env!("CARGO_BIN_EXE_darkroom"))
        .env_clear()
        .env("SMTP_PORT", "PRIVATE")
        .current_dir(dir.path())
        .arg("check-unraid")
        .args(args)
        .stdin(Stdio::from(fs::File::open(&path).expect("fixture")))
        .output()
        .expect("check");
    assert!(fs::read(path).expect("unchanged") == xml);
    assert_eq!(fs::read_dir(dir.path()).expect("no exports").count(), 2);
    let out = String::from_utf8(output.stdout).expect("text");
    let err = String::from_utf8(output.stderr).expect("text");
    assert!(!out.contains("PRIVATE") && !err.contains("PRIVATE"));
    assert_eq!(output.status.code(), Some(status), "{out} {err}");
    if args.is_empty() {
        assert_eq!(err.len(), 0, "unexpected diagnostic bytes");
    }
    out
}

fn check(entries: &str, status: i32) -> String {
    run(
        format!("<Container version='2'>{entries}</Container>").as_bytes(),
        status,
        &[],
    )
}

#[test]
fn shipped_template_and_every_current_dropdown_pass() {
    let out = run(CURRENT.as_bytes(), 0, &[]);
    assert!(!out.contains("Review") && !out.contains("missing"));
    let doc = roxmltree::Document::parse(CURRENT).expect("shipped template");
    for config in doc
        .descendants()
        .filter(|n| n.attribute("Type") == Some("Variable"))
    {
        let choices = config.attribute("Default").expect("default");
        if !choices.contains('|') {
            continue;
        }
        for choice in choices.split('|') {
            let mut xml = CURRENT.to_owned();
            xml.replace_range(config.first_child().expect("selection").range(), choice);
            let mut report = Vec::new();
            let code = darkroom::check_unraid(xml.as_bytes(), &mut report).expect("report");
            assert_eq!(code, 0, "{}", String::from_utf8_lossy(&report));
        }
    }
}

#[test]
fn custom_site_matches_by_target_and_keeps_zero_and_escaped_values() {
    let out = check(
        r#"
        <Name>PRIVATE</Name><Network>bridge</Network><WebUI>http://[IP]:[PORT:8888]/</WebUI>
        <Config Name="PRIVATE" Type="Port" Target="8888" Mode="tcp">23456</Config>
        <Config Type="Path" Mode="ro,slave" Target="/library/">/PRIVATE/A &amp; B</Config>
        <Config Type="Path" Mode="ro" Target="/settings">/PRIVATE/config</Config>
        <Config Type="Path" Mode="rw" Target="/app/.cache" Default="PRIVATE-cache"/>
        <Config Type="Variable" Target="PORT">8888</Config>
        <Config Type="Variable" Target="PHOTOS_DIR">/library</Config>
        <Config Type="Variable" Target="CONFIG_DIR">/settings</Config>
        <Config Type="Variable" Target="GALLERIES">Film, FAUNA</Config>
        <Config Type="Variable" Target="GALLERY_FILM_TAGLINE"><![CDATA[PRIVATE&]]></Config>
        <Config Type="Variable" Target="GALLERY_FAUNA_TITLE">PRIVATE</Config>
        <Config Type="Variable" Target="CORNER_RADIUS" Default="inherit|0|1">0</Config>
        <Config Type="Variable" Target="THEME">in<!--PRIVATE-->herit</Config>
        <Config Type="Variable" Target="ENCODE_CONCURRENCY">4</Config>
        <Config Type="Variable" Target="CONTACT_TO">PRIVATE@example.test</Config>
        <Config Type="Variable" Target="GMAIL_USER" Mask="true">PRIVATE@example.test</Config>
        <Config Type="Variable" Target="GMAIL_APP_PASSWORD" Mask="true" Default="PRIVATE"/>
    "#,
        0,
    );
    assert!(out.contains("CORNER_RADIUS  Overrides appearance.json"));
    assert!(!out.contains("THEME  Overrides"));
    assert!(out.contains("Overrides RESOURCE_PROFILE"));
    assert!(
        !out.contains("Unknown") && !out.contains("mapping missing") && !out.contains("Contact  ")
    );
    assert!(!out.contains("23456") && !out.contains("8888") && !out.contains("example.test"));
}

#[test]
fn old_template_reports_drift_and_private_extensions_without_failing_optional_omissions() {
    let out = check(
        r#"
        <Repository>PRIVATE/net-portfolios:latest</Repository><Shell>sh</Shell>
        <ExtraParams>PRIVATE</ExtraParams>
        <Config Type="Variable" Target="PRIVATE" Name="PRIVATE">PRIVATE</Config>
        <Config Type="Variable" Target="THEME" Default="classic|ocean">ocean</Config>
        <Config Type="Variable" Target="PROTECT_ORIGINALS" Default="false"/>
        <Config Type="Variable" Target="GMAIL_APP_PASSWORD">PRIVATE</Config>
        <Config Type="Path" Mode="rw" Target="/photos">/PRIVATE</Config>
        <Config Type="Variable" Target="BACKGROUND">PRIVATE</Config>
    "#,
        0,
    );
    for expected in [
        "Legacy template",
        "no shell",
        "Extra arguments",
        "Config #1  Variable  Unknown or obsolete",
        "Config #6  Variable  Unknown or obsolete",
        "Dropdown differs",
        "Overrides appearance.json",
        "makes originals public",
        "Restore masking",
        "Complete all three",
        "read-only mount",
        "Optional variables missing",
        "DOWNLOADS",
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
}

#[test]
fn invalid_options_and_duplicate_targets_are_errors_even_with_custom_defaults() {
    let out = check(
        r#"
        <Config Type="Variable" Target="PROTECT_ORIGINALS" Default="inherit|false|true"/>
        <Config Type="Variable" Target="GALLERIES">auto,PRIVATE</Config>
        <Config Type="Variable" Target="THEME" Default="PRIVATE|classic">PRIVATE</Config>
        <Config Type="Variable" Target="GALLERY_SPACING">3</Config>
        <Config Type="Variable" Target="DOWNLOADS"> true </Config>
        <Config Type="Variable" Target="SITE_NAME">PRIVATE</Config>
        <Config Type="Variable" Target="SITE_NAME"/>
        <Config Type="Variable" Target="TRUSTED_PROXIES">PRIVATE</Config>
        <Config Type="Variable" Target="PUBLIC_URL">https://PRIVATE.example/PRIVATE</Config>
        <Config Type="Variable" Target="SMTP_PORT">65536</Config>
        <Config Type="Variable" Target="TRUST_PROXY_HOPS">33</Config>
    "#,
        1,
    );
    for key in [
        "PROTECT_ORIGINALS",
        "GALLERIES",
        "THEME",
        "GALLERY_SPACING",
        "DOWNLOADS",
        "TRUSTED_PROXIES",
        "PUBLIC_URL",
        "SMTP_PORT",
        "TRUST_PROXY_HOPS",
    ] {
        assert!(
            out.lines()
                .any(|line| line.starts_with("Error") && line.contains(key)),
            "{key} in {out}"
        );
    }
    assert!(out.contains("entire list") && out.contains("Duplicate target"));
}

#[test]
fn marked_protection_needs_config_and_both_modes_limit_downloads() {
    let marked = r#"<Config Type="Variable" Target="PROTECT_ORIGINALS">true</Config>
        <Config Type="Variable" Target="DOWNLOADS">true</Config>"#;
    let out = check(marked, 1);
    assert!(out.contains("Map Config") && out.contains("watermark.png"));
    let with_config =
        format!(r#"{marked}<Config Type="Path" Target="/config" Mode="ro">/PRIVATE</Config>"#);
    let out = check(&with_config, 0);
    assert!(out.contains("watermark.png") && out.contains("limits original selections"));
    let out = check(&marked.replacen(">true<", ">unmarked<", 1), 0);
    assert!(
        out.contains("suppresses the visible mark") && out.contains("limits original selections")
    );
    assert!(out.contains("downloads.json"));
}

#[test]
fn mapping_conflicts_include_aliases_overlaps_protocol_and_overrides() {
    let out = check(
        r#"
        <Config Type="Path" Target="/photos" Mode="ro">/PRIVATE/photos</Config>
        <Config Type="Path" Target="/photos/./" Mode="ro">/PRIVATE/photos</Config>
        <Config Type="Path" Target="/app/.cache" Mode="ro">/PRIVATE/other/../photos/cache</Config>
        <Config Type="Variable" Target="CONFIG_DIR">/PRIVATE</Config>
        <Config Type="Port" Target="8080" Mode="udp">8181</Config>
        <Config Type="Port" Target="9999" Mode="tcp">8181</Config>
        <Config Type="Port" Target="9998" Mode="tcp">8181</Config>
        <Config Type="Port" Target="9997" Mode="tcp">99999</Config>
        <Config Type="Variable" Target="/config">PRIVATE</Config>
    "#,
        1,
    );
    for expected in [
        "Duplicate container target",
        "Photo Cache writable",
        "Overlapping mappings",
        "Match the override",
        "Duplicate TCP",
        "entry type",
        "Match the TCP",
        "65535",
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
}

#[test]
fn missing_mount_does_not_remove_a_container_root() {
    for (key, path, mode) in [
        ("CONFIG_DIR", "/photos/film", "ro"),
        ("CACHE_DIR", "/photos/other/../film", "rw"),
        ("PHOTOS_DIR", "/config/gallery", "ro"),
        ("CONFIG_DIR", "/app/.cache/settings", "ro"),
    ] {
        let out = check(
            &format!(
                r#"
            <Config Type="Variable" Target="{key}">{path}</Config>
            <Config Type="Path" Target="{path}" Mode="{mode}">/PRIVATE</Config>
        "#
            ),
            1,
        );
        assert!(out.contains("Overlapping mappings") && out.contains("container folders"));
    }
}

#[test]
fn gallery_mounts_must_not_expose_private_sources() {
    let site = r#"
        <Config Type="Path" Target="/photos" Mode="ro">/PRIVATE/photos</Config>
        <Config Type="Path" Target="/config" Mode="ro">/PRIVATE/settings</Config>
        <Config Type="Path" Target="/app/.cache" Mode="rw">/PRIVATE/cache</Config>"#;
    let gallery = |source: &str| {
        format!(
            r#"
        <Config Type="Path" Target="/photos/film" Mode="ro">{source}</Config>"#
        )
    };
    for source in [
        "/PRIVATE/settings",
        "/PRIVATE/cache",
        "/PRIVATE/settings/art",
        "/PRIVATE/else/../cache/art",
        "/PRIVATE",
    ] {
        let out = check(&format!("{site}{}", gallery(source)), 1);
        assert!(out.contains("out of all Photos mounts"));
    }
    for source in [
        "/PRIVATE/settings-public",
        "/PRIVATE/photos/film",
        "PRIVATE-volume",
    ] {
        let out = check(&format!("{site}{}", gallery(source)), 0);
        assert!(!out.contains("Extra or obsolete mount"));
    }
    let custom = r#"
        <Config Type="Variable" Target="PHOTOS_DIR">/library</Config>
        <Config Type="Path" Target="/library" Mode="ro">/PRIVATE/photos</Config>
        <Config Type="Path" Target="/config" Mode="ro">PRIVATE-volume</Config>
        <Config Type="Path" Target="/library/film" Mode="ro">PRIVATE-volume</Config>"#;
    assert!(check(custom, 1).contains("out of all Photos mounts"));
    let galleries_only = r#"
        <Config Type="Variable" Target="PHOTOS_DIR">/library</Config>
        <Config Type="Path" Target="/library/film" Mode="ro">/PRIVATE/film</Config>
        <Config Type="Path" Target="/config" Mode="ro">/PRIVATE/config</Config>"#;
    check(galleries_only, 0);
    let conflict = galleries_only.replace("/PRIVATE/film", "/PRIVATE/config");
    assert!(check(&conflict, 1).contains("out of all Photos mounts"));
}

#[test]
fn only_exact_inherit_or_no_override_gets_file_protection_advice() {
    let entry = |value: &str| {
        format!(r#"<Config Type="Variable" Target="PROTECT_ORIGINALS">{value}</Config>"#)
    };
    for value in ["INHERIT", " inherit ", "inherit&#xFEFF;"] {
        let out = check(&entry(value), 1);
        assert!(out.contains("prevents startup"));
        assert!(!out.contains("With inherit or no override"));
    }
    for value in ["inherit", ""] {
        assert!(check(&entry(value), 0).contains("With inherit or no override"));
    }
}

#[test]
fn refuses_ambiguous_or_external_xml_and_never_echoes_parser_errors() {
    for xml in [
        "<PRIVATE/>",
        "<Container/>",
        "<Container><Config></PRIVATE>",
        "<Container><Config><PRIVATE/></Config></Container>",
        "<Container><PRIVATE><Config/></PRIVATE></Container>",
        "<!DOCTYPE Container SYSTEM 'file:///PRIVATE'><Container><Config/></Container>",
        "<!DOCTYPE Container [<!ENTITY x SYSTEM 'https://PRIVATE.invalid'>]><Container><Config>&x;</Config></Container>",
        "<Container xmlns:xi='http://www.w3.org/2001/XInclude'><xi:include href='file:///PRIVATE'/><Config/></Container>",
        "<?xml-stylesheet href='https://PRIVATE.invalid'?><Container><Config/></Container>",
    ] {
        assert!(run(xml.as_bytes(), 2, &[]).contains("valid UTF-8"));
    }
    run(b"PRIVATE\xff", 2, &[]);
    run(&vec![b' '; 512 * 1024 + 1], 2, &[]);
    run(b"", 2, &["PRIVATE.xml"]);
}
