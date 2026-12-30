//! Synthetic metadata on tiny test photos for the CLI and gallery viewer.
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use darkroom::{AppState, jsenv::Env, router_with, startup_at};
use serde_json::json;
use tower::ServiceExt;

const JPEG: &[u8] = include_bytes!("fixtures/square.jpeg");
const PNG: &[u8] = include_bytes!("fixtures/tall.png");
const WEBP: &[u8] = include_bytes!("fixtures/rotated.webp");

fn run(dir: &Path, args: &[&str], status: i32) -> String {
    let (code, stdout) = capture(dir, args);
    assert_eq!(code, status, "{stdout}");
    stdout
}

fn capture(dir: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_darkroom"))
        .env_clear()
        .env("CACHE_DIR", dir.join("cache"))
        .current_dir(dir)
        .arg("check-metadata")
        .args(args)
        .output()
        .expect("run check");
    let stdout = String::from_utf8(out.stdout).expect("report");
    let stderr = String::from_utf8(out.stderr).expect("errors");
    assert!(!stdout.contains("PRIVATE") && !stderr.contains("PRIVATE"));
    assert!(!dir.join("cache").exists());
    (out.status.code().expect("exit code"), stdout)
}

fn entry(out: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32) {
    out.extend(tag.to_le_bytes());
    out.extend(kind.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(value.to_le_bytes());
}

fn tagged() -> Vec<u8> {
    let mut tiff = b"II*\0\x08\0\0\0\x03\0".to_vec();
    entry(&mut tiff, 0x013b, 2, 8, 110); // artist
    entry(&mut tiff, 0x8769, 4, 1, 50); // Exif IFD
    entry(&mut tiff, 0x8825, 4, 1, 92); // GPS IFD
    tiff.extend([0, 0, 0, 0, 3, 0]);
    entry(&mut tiff, 0x9286, 7, 8, 110); // user comment
    entry(&mut tiff, 0xa431, 2, 8, 110); // camera serial
    entry(&mut tiff, 0xa435, 2, 8, 110); // lens serial
    tiff.extend([0, 0, 0, 0, 1, 0]);
    entry(&mut tiff, 0x0002, 5, 3, 118); // latitude
    tiff.extend([0; 4]);
    tiff.extend(b"PRIVATE\0");
    for n in [42_u32, 1, 13, 1, 7, 1] {
        tiff.extend(n.to_le_bytes());
    }
    tiff
}

fn app1(payload: &[u8]) -> Vec<u8> {
    let len = u16::try_from(payload.len() + 2).expect("small segment");
    let mut bytes = vec![0xff, 0xe1];
    bytes.extend(len.to_be_bytes());
    bytes.extend(payload);
    bytes
}

fn jpeg(tiff: &[u8]) -> Vec<u8> {
    let segment = app1(&[b"Exif\0\0", tiff].concat());
    [&JPEG[..2], &segment, &JPEG[2..]].concat()
}

fn xmp(properties: &str) -> Vec<u8> {
    let packet = format!(
        r#"<?xpacket begin="" id="test"?>
        <x:xmpmeta xmlns:x="adobe:ns:meta/">
          <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
                   xmlns:d="http://purl.org/dc/elements/1.1/" xmlns:dc="urn:private">
            <rdf:Description rdf:about="">
              <d:creator>PRIVATE</d:creator><dc:title>PRIVATE</dc:title>
              <dc:region><rdf:Description><d:title>PRIVATE</d:title></rdf:Description></dc:region>
              {properties}
            </rdf:Description>
            <rdf:Description rdf:about="urn:other"><d:description>PRIVATE</d:description></rdf:Description>
          </rdf:RDF>
        </x:xmpmeta><?xpacket end="w"?>"#
    );
    app1(&[b"http://ns.adobe.com/xap/1.0/\0", packet.as_bytes()].concat())
}

#[test]
fn publication_reviews_gps_and_only_counts_enabled_unsuppressed_captions() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let folder = root.join("photos/fauna");
    fs::create_dir_all(&folder)?;
    fs::create_dir(root.join("config"))?;
    let packet = xmp("<d:title>PRIVATE</d:title>");
    let gps = jpeg(&tagged());
    let bytes = [&gps[..2], &packet, &gps[2..]].concat();
    let file = folder.join("IMG_1234.jpg");
    fs::write(&file, &bytes)?;
    let check = |captions: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_darkroom"))
            .env_clear()
            .current_dir(root)
            .env("SHOW_PHOTO_CAPTIONS", captions)
            .env("PROTECT_ORIGINALS", "unmarked")
            .arg("check-publication")
            .output()
            .expect("offline check");
        let out = String::from_utf8(output.stdout).expect("summary");
        assert_eq!(output.status.code(), Some(1), "{out}");
        assert_eq!(output.stderr, b"");
        assert!(!out.contains("PRIVATE") && !out.contains("1234"));
        assert!(
            out.contains("GPS metadata") && out.contains("1 flagged"),
            "{out}"
        );
        out
    };
    assert!(check("false").contains("add alt text"));
    let out = check("true");
    assert!(
        out.contains("public display") && !out.contains("add alt text"),
        "{out}"
    );
    fs::write(
        root.join("config/content.json"),
        json!({"categories":[{"id":"fauna","title":"PRIVATE","layout":"featured","photos":[
            {"src":"images/fauna/IMG_1234.jpg","w":1,"h":1,"caption":""}
        ]}]})
        .to_string(),
    )?;
    assert!(check("true").contains("add alt text"));
    fs::write(
        root.join("config/appearance.json"),
        r#"{"photoText":[{"gallery":"fauna","file":"IMG_1234.jpg","alt":"PRIVATE"}]}"#,
    )?;
    assert!(!check("false").contains("add alt text"));
    assert_eq!(fs::read(file)?, bytes);
    assert!(!root.join(".cache").exists());
    Ok(())
}

fn iptc(data: &[u8]) -> Vec<u8> {
    let mut payload = b"Photoshop 3.0\x008BIM\x04\x04\x02ab\0".to_vec();
    let length = u32::try_from(data.len()).expect("small dataset");
    payload.extend(length.to_be_bytes());
    payload.extend(data);
    if data.len() % 2 == 1 {
        payload.push(0);
    }
    let mut segment = app1(&payload);
    segment[1] = 0xed;
    segment
}

fn camera() -> Vec<u8> {
    let mut tiff = b"II*\0\x08\0\0\0\x04\0".to_vec();
    entry(&mut tiff, 0x0110, 2, 6, 214); // model
    entry(&mut tiff, 0x013b, 2, 8, 182); // artist
    entry(&mut tiff, 0x8769, 4, 1, 62);
    entry(&mut tiff, 0x8825, 4, 1, 164);
    tiff.extend([0, 0, 0, 0, 8, 0]);
    entry(&mut tiff, 0x829a, 5, 1, 190); // exposure time
    entry(&mut tiff, 0x829d, 5, 1, 198); // f-number
    entry(&mut tiff, 0x8827, 3, 1, 400);
    entry(&mut tiff, 0x9003, 2, 8, 182); // date
    entry(&mut tiff, 0x920a, 5, 1, 206); // focal length
    entry(&mut tiff, 0xa431, 2, 8, 182); // serial
    entry(&mut tiff, 0xa434, 2, 73, 220); // lens model
    entry(&mut tiff, 0xa435, 2, 8, 182); // lens serial
    tiff.extend([0, 0, 0, 0, 1, 0]);
    entry(&mut tiff, 0x0012, 2, 8, 182); // GPS map datum
    tiff.extend([0; 4]);
    tiff.extend(b"PRIVATE\0");
    for n in [1_u32, 125, 28, 10, 50, 1] {
        tiff.extend(n.to_le_bytes());
    }
    tiff.extend(b"X <&>\0");
    tiff.extend([b'L'; 72]);
    tiff.push(0);
    tiff
}

fn gallery(root: &Path) -> std::io::Result<(darkroom::config::Config, darkroom::content::Content)> {
    let dir = root.join("photos/film");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("1.jpg"), jpeg(&camera()))?;
    fs::write(dir.join("2.jpg"), JPEG)?;
    fs::write(dir.join("3.jpg"), jpeg(b"PRIVATE"))?;
    let mut partial = camera();
    partial[194..198].fill(0); // invalid shutter denominator
    partial[221] = b'\n'; // invalid model
    fs::write(dir.join("4.png"), png(b"eXIf", &partial))?;
    let (cfg, mut content) = startup_at(&Env::empty(), root).expect("site");
    let film = content.model["categories"]
        .as_array_mut()
        .expect("galleries")
        .iter_mut()
        .find(|c| c["id"] == "film")
        .expect("film");
    film["photos"] = json!([{
        "src":"images/film/1.jpg", "w":1, "h":1, "caption":"Evening light", "viewerExif":"PRIVATE"
    }]);
    Ok((cfg, content))
}

async fn page(state: &AppState, path: &str) -> String {
    let response = router_with(state.clone())
        .oneshot(
            axum::http::Request::get(path)
                .body(axum::body::Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), 200);
    let body = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("page");
    String::from_utf8(body.to_vec()).expect("text")
}

fn tile_names(html: &str) -> Vec<&str> {
    html.split(r#"class="frame""#)
        .skip(1)
        .map(|tile| {
            let src = tile.split_once(" src=\"").expect("tile image").1;
            let path = src.split_once('?').expect("versioned source").0;
            path.rsplit_once('/').expect("filename").1
        })
        .collect()
}

#[tokio::test]
async fn photo_order_keeps_curated_photos_first_and_links_stable() -> std::io::Result<()> {
    use std::time::{Duration, UNIX_EPOCH};

    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("photos/film");
    fs::create_dir_all(&dir)?;
    for (name, seconds) in [("1", 2), ("2", 3), ("5", 1), ("10", 3), ("a", 0), ("b", 4)] {
        let path = dir.join(format!("{name}.jpg"));
        fs::write(&path, JPEG)?;
        fs::File::open(path)?.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))?;
    }
    let mut env = Env::empty();
    env.set("GALLERIES", "film");
    let (cfg, mut content) = startup_at(&env, tmp.path()).expect("site");
    content.model["categories"][0]["photos"] = json!([
        {"src":"images/film/b.jpg", "w":1, "h":1},
        {"src":"images/film/a.jpg", "w":1, "h":1}
    ]);
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let initial = page(&state, "/film").await;
    let by_name = ["b.jpg", "a.jpg", "1.jpg", "2.jpg", "5.jpg", "10.jpg"];
    let newest = ["b.jpg", "a.jpg", "2.jpg", "10.jpg", "1.jpg", "5.jpg"];
    let oldest = ["b.jpg", "a.jpg", "5.jpg", "1.jpg", "2.jpg", "10.jpg"];
    assert_eq!(tile_names(&initial), by_name);
    let links = r#"class="permalink" href=""#;
    let original = initial.split(links).nth(3).expect("link to 1.jpg");
    let href = original.split_once('"').expect("href").0;
    for (mode, expected, position) in [
        ("newest", newest, 5),
        ("oldest", oldest, 4),
        ("unknown", by_name, 3),
    ] {
        env.set("PHOTO_ORDER", mode);
        let (cfg, _) = startup_at(&env, tmp.path()).expect("site");
        state.refresh(&cfg, content.clone(), 2026)?;
        let html = page(&state, "/film").await;
        assert_eq!(tile_names(&html), expected);
        let link = html.split(links).nth(position).expect("link");
        assert_eq!(link.split_once('"').expect("href").0, href);
    }
    Ok(())
}

#[tokio::test]
async fn studio_photo_order_keeps_the_configured_tail_on_refresh() -> std::io::Result<()> {
    use std::time::{Duration, UNIX_EPOCH};

    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("photos/film");
    fs::create_dir_all(&dir)?;
    let add = |name: &str, seconds| -> std::io::Result<()> {
        let path = dir.join(name);
        fs::write(&path, JPEG)?;
        fs::File::open(path)?.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
    };
    add("a.jpg", 1)?;
    add("b.jpg", 2)?;
    add("c.jpg", 3)?;
    add("雪 #1.jpg", 4)?;
    add("d.jpg", 5)?;
    let other = tmp.path().join("photos/urban");
    fs::create_dir(&other)?;
    for name in ["a.jpg", "secret.jpg"] {
        fs::write(other.join(name), JPEG)?;
    }
    let config = tmp.path().join("config");
    fs::create_dir(&config)?;
    fs::write(
        config.join("appearance.json"),
        r#"{"galleries":[{"id":"film","photoOrder":["secret.jpg","a.jpg","雪 #1.jpg","B.jpg"]}]}"#,
    )?;
    let mut env = Env::empty();
    env.set("GALLERIES", "film,urban")
        .set("PHOTO_ORDER", "newest");
    let (cfg, content) = startup_at(&env, tmp.path()).expect("site");
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    assert_eq!(
        tile_names(&page(&state, "/film").await),
        ["a.jpg", "%E9%9B%AA%20%231.jpg", "d.jpg", "c.jpg", "b.jpg"]
    );
    add("e.jpg", 6)?;
    fs::remove_file(dir.join("雪 #1.jpg"))?;
    state.refresh(&cfg, content, 2026)?;
    assert_eq!(
        tile_names(&page(&state, "/film").await),
        ["a.jpg", "e.jpg", "d.jpg", "c.jpg", "b.jpg"]
    );
    Ok(())
}

#[tokio::test]
async fn studio_text_preserves_discovery_links_and_field_precedence() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let config = root.join("config");
    fs::create_dir(&config)?;
    let packet = xmp("<d:title>Embedded</d:title><d:description>Lightroom note</d:description>");
    let image = [&JPEG[..2], &packet, &JPEG[2..]].concat();
    for folder in ["film", "Night Walk"] {
        let dir = root.join("photos").join(folder);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("雪 #1.jpg"), &image)?;
    }
    let mut env = Env::empty();
    env.set("GALLERIES", "auto");
    let render = || {
        let (cfg, content) = startup_at(&env, root).expect("site");
        AppState::new(&cfg, content, 2026)
    };
    let original = page(&render()?, "/film").await;
    fs::write(
        config.join("appearance.json"),
        json!({"photoText":[
            {"gallery":"film","file":"雪 #1.jpg","caption":"Dawn <&>","alt":"Shore \"A\"","copyright":"Coast <&>"},
            {"gallery":"Night-Walk","file":"雪 #1.jpg","description":"Blue <sky>"},
            {"gallery":"film","file":"missing.jpg","caption":"PRIVATE"},
            {"gallery":"film","file":"other.jpg","caption":"","description":"","copyright":""}
        ]})
        .to_string(),
    )?;
    let site = render()?;
    let film = page(&site, "/film").await;
    let link = original
        .split_once(r#"class="permalink" href=""#)
        .expect("link")
        .1;
    assert!(film.contains(link.split_once('"').expect("photo id").0));
    assert!(film.contains("<figcaption>Dawn &lt;&amp;&gt;</figcaption>"));
    assert!(film.contains(r#"alt="Shore &quot;A&quot;""#));
    assert_eq!(film.matches("Copyright · Coast &lt;&amp;&gt;").count(), 1);
    assert!(!film.contains("PRIVATE") && !film.contains("Lightroom note"));
    let night = page(&site, "/Night-Walk").await;
    assert!(!night.contains("Coast"));
    assert!(night.contains(r#"<p tabindex="0">Blue &lt;sky&gt;</p>"#));
    assert!(!night.contains("Dawn") && !night.contains("Embedded"));

    let mut enabled = Env::empty();
    enabled
        .set("GALLERIES", "auto")
        .set("SHOW_PHOTO_CAPTIONS", "true");
    let (cfg, content) = startup_at(&enabled, root).expect("JPEG import");
    let enabled_site = AppState::new(&cfg, content, 2026)?;
    let enabled_film = page(&enabled_site, "/film").await;
    let enabled_night = page(&enabled_site, "/Night-Walk").await;
    assert!(enabled_film.contains("Dawn &lt;&amp;&gt;<br>Lightroom note"));
    assert!(enabled_night.contains("Embedded<br>Blue &lt;sky&gt;"));
    assert!(enabled_night.contains(r#"alt="Blue &lt;sky&gt;""#));

    fs::write(root.join("photos/film/other.jpg"), &image)?;
    fs::write(
        config.join("content.json"),
        json!({"categories":[{"id":"film","title":"Film","layout":"film","photos":[
            {"src":"images/film/%E9%9B%AA%20%231.jpg","w":1,"h":1,"caption":"Old","description":"Authored"}
        ]}]}).to_string(),
    )?;
    let off = page(&render()?, "/film").await;
    assert!(!off.contains("<br>Authored"));
    env.set("SHOW_PHOTO_CAPTIONS", "true");
    let (cfg, content) = startup_at(&env, root).expect("curated");
    let site = AppState::new(&cfg, content, 2026)?;
    let on = page(&site, "/film").await;
    assert!(on.contains("Dawn &lt;&amp;&gt;<br>Authored"));
    assert!(!on.contains("Embedded") && !on.contains("Lightroom note"));
    assert_eq!(tile_names(&on), ["%E9%9B%AA%20%231.jpg", "other.jpg"]);

    // A second published use of that name is ambiguous. Neither receives the edit.
    fs::write(
        config.join("content.json"),
        json!({"categories":[{"id":"film","title":"Film","layout":"film","photos":[
            {"src":"images/Night%20Walk/%E9%9B%AA%20%231.jpg","w":1,"h":1,"caption":"Old","alt":"My alt"}
        ]}]}).to_string(),
    )?;
    let (cfg, content) = startup_at(&env, root).expect("ambiguous");
    let ambiguous = page(&AppState::new(&cfg, content, 2026)?, "/film").await;
    assert!(!ambiguous.contains("Dawn") && !ambiguous.contains("Shore"));
    assert!(!ambiguous.contains("Coast"));
    assert!(ambiguous.contains("Old<br>Lightroom note") && ambiguous.contains("My alt"));
    Ok(())
}

#[tokio::test]
async fn copyright_requires_an_explicit_credit_and_never_labels_the_photo() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let config = root.join("config");
    fs::create_dir(&config)?;
    let dir = root.join("photos/film");
    fs::create_dir_all(&dir)?;
    let rights = xmp("<d:rights>PRIVATE rights</d:rights>");
    let image = [&JPEG[..2], &rights, &JPEG[2..]].concat();
    fs::write(dir.join("shore.jpg"), &image)?;
    fs::write(
        config.join("content.json"),
        json!({"categories":[{"id":"film","title":"Film","layout":"film","photos":[
            {"src":"images/film/shore.jpg","w":1,"h":1,"copyright":"PRIVATE key"}
        ]}]})
        .to_string(),
    )?;
    let mut env = Env::empty();
    env.set("GALLERIES", "film")
        .set("SHOW_PHOTO_CAPTIONS", "true")
        .set("SHOW_EXIF", "true");
    for credit in [None, Some(""), Some("A <Studio>")] {
        if let Some(value) = credit {
            fs::write(
                config.join("appearance.json"),
                json!({"photoText":[{"gallery":"film","file":"shore.jpg","copyright":value}]})
                    .to_string(),
            )?;
        }
        let (cfg, content) = startup_at(&env, root).expect("site");
        let film = page(&AppState::new(&cfg, content, 2026)?, "/film").await;
        assert!(!film.contains("PRIVATE"));
        assert!(film.contains(r#"alt="Shore""#));
        if credit == Some("A <Studio>") {
            assert!(film.contains(
                r#"<p tabindex="0"><span class="copyright">Copyright · A &lt;Studio&gt;</span></p>"#
            ));
        } else {
            assert!(!film.contains("Copyright ·"));
        }
    }
    assert_eq!(fs::read(dir.join("shore.jpg"))?, image);
    Ok(())
}

fn dated(date: &[u8; 19]) -> Vec<u8> {
    let mut tiff = b"II*\0\x08\0\0\0\x01\0".to_vec();
    entry(&mut tiff, 0x8769, 4, 1, 26);
    tiff.extend([0, 0, 0, 0, 2, 0]);
    entry(&mut tiff, 0x8827, 3, 1, 400);
    entry(&mut tiff, 0x9003, 2, 20, 56);
    tiff.extend([0; 4]);
    tiff.extend(date);
    tiff.push(0);
    jpeg(&tiff)
}

#[tokio::test]
async fn photo_order_refreshes_private_capture_times() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("photos/First Roll");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("1.jpg"), dated(b"2025:02:29 12:00:00"))?;
    fs::write(dir.join("2.jpg"), JPEG)?;
    fs::write(dir.join("3.jpg"), dated(b"2024:03:01 24:00:00"))?;
    fs::write(dir.join("4.jpg"), dated(b"2024:02:29 11:59:59"))?;
    for name in ["8.jpg", "10.jpg"] {
        fs::write(dir.join(name), dated(b"2024:02:29 12:00:00"))?;
    }
    let mut env = Env::empty();
    env.set("GALLERIES", "auto");
    let (cfg, content) = startup_at(&env, tmp.path()).expect("site");
    let state = AppState::new(&cfg, content, 2026)?;
    env.set("PHOTO_ORDER", "date-taken");
    let (mut cfg, content) = startup_at(&env, tmp.path()).expect("site");
    state.refresh(&cfg, content.clone(), 2026)?;
    let html = page(&state, "/First-Roll").await;
    assert_eq!(
        tile_names(&html),
        ["8.jpg", "10.jpg", "4.jpg", "1.jpg", "2.jpg", "3.jpg"]
    );
    assert!(!html.contains("ISO 400"));
    for text in [
        html,
        page(&state, "/images/First%20Roll/").await,
        fs::read_to_string(cfg.cache_dir.join("manifest.json"))?,
    ] {
        assert!(!text.contains("2024:02") && !text.contains("date_taken"));
    }
    fs::write(dir.join("2.jpg"), dated(b"2026:01:01 00:00:00"))?;
    state.refresh(&cfg, content.clone(), 2026)?;
    assert_eq!(tile_names(&page(&state, "/First-Roll").await)[0], "2.jpg");
    cfg.show_exif = true;
    state.refresh(&cfg, content, 2026)?;
    let on = page(&state, "/First-Roll").await;
    assert_eq!(tile_names(&on)[0], "2.jpg");
    assert!(on.contains("ISO 400") && !on.contains("2026:01"));
    Ok(())
}

#[tokio::test]
async fn embedded_text_is_opt_in_escaped_and_bound_to_the_current_photo() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("photos/film");
    fs::create_dir_all(&dir)?;
    let title = r#"<d:title><rdf:Alt>
        <rdf:li xml:lang="de">PRIVATE</rdf:li>
        <rdf:li xml:lang="x-default">Café &amp; light</rdf:li>
        </rdf:Alt></d:title>"#;
    let desc = r#"<d:description><rdf:Alt>
        <rdf:li xml:lang="x-default">Evening  &lt;script&gt; "dusk"</rdf:li>
        </rdf:Alt></d:description>"#;
    let path = dir.join("01-blue-hill--feature.jpg");
    let original = jpeg(&camera());
    let packet = xmp(&format!("{title}{desc}"));
    fs::write(&path, [&original[..2], &packet, &original[2..]].concat())?;
    let report = run(tmp.path(), &["photos"], 1);
    assert!(report.contains("XMP") && !report.contains("Café"));

    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://photos.example");
    let (mut cfg, content) = startup_at(&env, tmp.path()).expect("site");
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let off = page(&state, "/film").await;
    assert!(off.contains(r#"alt="Blue hill""#));
    assert!(!off.contains("Café") && !off.contains("Evening"));
    let link = off.split_once(r#"href="/photo/"#).expect("photo link").1;
    let key = link.split_once('#').expect("fragment").0;

    cfg.show_photo_captions = true;
    state.refresh(&cfg, content.clone(), 2026)?;
    let on = page(&state, "/film").await;
    assert!(!on.contains("PRIVATE") && !on.contains("ISO 400"));
    assert!(on.contains("<figcaption>Café &amp; light</figcaption>"));
    let description = "Evening &lt;script&gt; &quot;dusk&quot;";
    assert!(on.contains(&format!(r#"alt="{description}""#)));
    assert!(on.contains(&format!(
        r#"<p tabindex="0">Café &amp; light<br>{description}</p>"#
    )));
    let shared = page(&state, &format!("/photo/{key}")).await;
    assert!(shared.contains(&format!(
        r#"property="og:description" content="{description}""#
    )));
    for other in [
        page(&state, "/images/film/").await,
        fs::read_to_string(cfg.cache_dir.join("manifest.json"))?,
    ] {
        assert!(
            !other.contains("Café") && !other.contains("Evening") && !other.contains("PRIVATE")
        );
    }
    cfg.show_photo_captions = false;
    state.refresh(&cfg, content.clone(), 2026)?;
    assert_eq!(page(&state, "/film").await, off);
    cfg.show_photo_captions = true;
    cfg.show_exif = true;
    state.refresh(&cfg, content.clone(), 2026)?;
    let both = page(&state, "/film").await;
    assert!(both.contains("Café") && both.contains("ISO 400") && !both.contains("PRIVATE"));
    fs::write(path, JPEG)?;
    state.refresh(&cfg, content, 2026)?;
    let replaced = page(&state, "/film").await;
    assert!(replaced.contains(r#"alt="Blue hill""#) && !replaced.contains("Café"));
    Ok(())
}

#[tokio::test]
async fn authored_description_wins_in_the_viewer_and_preview() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://photos.example");
    let (mut cfg, mut content) = startup_at(&env, tmp.path()).expect("site");
    let dir = tmp.path().join("photos/film");
    fs::create_dir_all(&dir)?;
    let packet = xmp("<d:title>Dawn</d:title><d:description>PRIVATE</d:description>");
    let film = content.model["categories"]
        .as_array_mut()
        .expect("categories")
        .iter_mut()
        .find(|g| g["id"] == "film")
        .expect("film");
    film["photos"] = json!([]);
    for (name, description) in [("1.jpg", "Morning mist"), ("2.jpg", "Dawn"), ("3.jpg", " ")] {
        fs::write(dir.join(name), [&JPEG[..2], &packet, &JPEG[2..]].concat())?;
        film["photos"].as_array_mut().expect("photos").push(json!({
            "src":format!("images/film/{name}"), "w":1, "h":1, "description":description
        }));
    }
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let off = page(&state, "/film").await;
    assert!(!off.contains(r#"<p tabindex="0">"#));
    cfg.show_photo_captions = true;
    state.refresh(&cfg, content, 2026)?;
    let on = page(&state, "/film").await;
    assert!(!on.contains("PRIVATE"));
    assert!(on.contains(r#"<p tabindex="0">Dawn<br>Morning mist</p>"#));
    assert_eq!(on.matches(r#"<p tabindex="0">Dawn</p>"#).count(), 2);
    let link = on.split_once(r#"href="/photo/"#).expect("photo link").1;
    let key = link.split_once('#').expect("fragment").0;
    let shared = page(&state, &format!("/photo/{key}")).await;
    assert!(shared.contains(r#"property="og:description" content="Morning mist""#));
    Ok(())
}

#[tokio::test]
async fn iptc_only_and_authored_fields_and_malformed_packets() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let (mut cfg, mut content) = gallery(tmp.path())?;
    cfg.show_photo_captions = true;
    let dir = tmp.path().join("photos/film");
    let iim = b"\x1c\x01\x5a\0\x03\x1b%G\x1c\x02\x05\0\x04Dawn\x1c\x02\x50\0\x07PRIVATE\x1c\x02\x78\0\x08Sun rise";
    let legacy = iptc(iim);
    let private = xmp("<d:title>PRIVATE</d:title><d:description>PRIVATE</d:description>");
    let film = content.model["categories"]
        .as_array_mut()
        .expect("categories")
        .iter_mut()
        .find(|g| g["id"] == "film")
        .expect("film");
    let authored = &mut film["photos"][0];
    authored["alt"] = json!("My alt");
    authored["description"] = json!("My description");
    film["photos"].as_array_mut().expect("photos").push(json!({
        "src":"images/film/08-empty.jpg", "w":1, "h":1, "caption":"", "description":""
    }));
    let write = |name: &str, data: &[u8]| {
        fs::write(dir.join(name), [&JPEG[..2], data, &JPEG[2..]].concat())
    };
    write("1.jpg", &private)?;
    write("IMG_1234.jpg", &legacy)?;
    write(
        "3.jpg",
        &[legacy.clone(), xmp("<d:title>New</d:title>")].concat(),
    )?;
    write("05-truncated.jpg", &iptc(&iim[..iim.len() - 1]))?;
    let dtd =
        app1(b"http://ns.adobe.com/xap/1.0/\0<!DOCTYPE x SYSTEM 'https://invalid.example/a'><x/>");
    write("06-invalid.jpg", &[dtd, legacy.clone()].concat())?;
    write("07-duplicate.jpg", &[private.as_slice(), &private].concat())?;
    write("08-empty.jpg", &private)?;
    let oversized = xmp(&format!(
        "<d:title>{}</d:title><d:description>{}</d:description>",
        "x".repeat(257),
        "y".repeat(2049)
    ));
    write("09-oversized.jpg", &oversized)?;
    let nested = xmp("<d:title><rdf:Description>PRIVATE</rdf:Description></d:title>");
    write("10-nested.jpg", &nested)?;
    let missing_nul = app1(b"http://ns.adobe.com/xap/1.0/<broken/>");
    write("11-malformed.jpg", &[legacy, missing_nul].concat())?;
    let state = AppState::new(&cfg, content, 2026)?;
    let html = page(&state, "/film").await;
    assert!(!html.contains("PRIVATE"));
    assert!(html.contains(r#"alt="My alt""#));
    assert!(html.contains(r#"itemprop="description" content="My description""#));
    assert!(html.contains("<figcaption>Evening light</figcaption>"));
    assert!(html.contains("<figcaption>Dawn</figcaption>"));
    assert!(html.contains(r#"alt="Sun rise""#));
    assert!(html.contains(r#"alt="New""#));
    for fallback in [
        "Truncated",
        "Invalid",
        "Duplicate",
        "Empty",
        "Oversized",
        "Nested",
        "Malformed",
    ] {
        assert!(html.contains(&format!(r#"alt="{fallback}""#)));
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires Node, Playwright and its browsers"]
async fn viewer_exif_browsers() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let (_, content) = gallery(tmp.path())?;
    let original = jpeg(&camera());
    let packet = xmp(&format!(
        "<d:description>{}</d:description>",
        "Last light over the harbour. ".repeat(40)
    ));
    fs::write(
        tmp.path().join("photos/film/1.jpg"),
        [&original[..2], &packet, &original[2..]].concat(),
    )?;
    let title = xmp(&format!(
        "<d:title>{}</d:title>",
        "Morning mist over ".repeat(10)
    ));
    fs::write(
        tmp.path().join("photos/film/2.jpg"),
        [&JPEG[..2], &title, &JPEG[2..]].concat(),
    )?;
    let urban = tmp.path().join("photos/urban");
    fs::create_dir_all(&urban)?;
    fs::write(urban.join("01-IMG_1234.jpg"), JPEG)?;
    for n in 2..=6 {
        fs::write(urban.join(format!("{n}.jpg")), JPEG)?;
    }
    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://photos.example");
    let (mut cfg, _) = startup_at(&env, tmp.path()).expect("site");
    cfg.show_exif = true;
    cfg.show_photo_captions = true;
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let status = tokio::task::spawn_blocking(move || {
        Command::new("node")
            .args(["tests/viewer.cjs", &url, "--exif", "--previews"])
            .status()
    })
    .await?;
    server.abort();
    assert!(status?.success());
    Ok(())
}

#[tokio::test]
async fn viewer_only_publishes_selected_settings_for_the_current_original() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let (mut cfg, content) = gallery(tmp.path())?;
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let off = page(&state, "/film").await;
    assert!(
        !off.contains("PRIVATE") && !off.contains("ISO 400") && !off.contains("class=\"exif\"")
    );
    cfg.show_exif = true;
    state.refresh(&cfg, content.clone(), 2026)?;
    let on = page(&state, "/film").await;
    assert!(!on.contains("PRIVATE"));
    assert!(on.contains("<figcaption>Evening light</figcaption>"));
    assert!(on.contains(r#"<p tabindex="0">Evening light<span class="exif">"#));
    assert_eq!(on.matches(r#"alt="Evening light""#).count(), 2);
    let tiles = on.split_once(r#"<div class="viewer""#).expect("viewer").0;
    assert!(tiles.contains(r#"itemprop="caption" content="Evening light""#));
    assert!(!tiles.contains("ISO 400"));
    let settings: Vec<_> = on
        .split("<span class=\"exif\">")
        .skip(1)
        .map(|s| s.split_once("</span>").expect("settings").0)
        .collect();
    assert_eq!(
        settings,
        [
            format!(
                "X &lt;&amp;&gt; · {} · 50 mm · f/2.8 · 1/125 s · ISO 400",
                "L".repeat(72)
            ),
            "X &lt;&amp;&gt; · 50 mm · f/2.8 · ISO 400".to_owned()
        ]
    );
    for other in [
        page(&state, "/images/film/").await,
        page(&state, "/about").await,
        fs::read_to_string(cfg.cache_dir.join("manifest.json"))?,
    ] {
        assert!(!other.contains("PRIVATE") && !other.contains("ISO 400"));
    }
    state.refresh(&cfg, content.clone(), 2026)?;
    assert_eq!(page(&state, "/film").await, on);
    cfg.show_exif = false;
    state.refresh(&cfg, content.clone(), 2026)?;
    assert_eq!(page(&state, "/film").await, off);
    cfg.show_exif = true;
    state.refresh(&cfg, content.clone(), 2026)?;
    fs::write(tmp.path().join("photos/film/1.jpg"), JPEG)?;
    state.refresh(&cfg, content, 2026)?;
    let replaced = page(&state, "/film").await;
    assert_eq!(replaced.matches("ISO 400").count(), 1);
    assert!(!replaced.contains("1/125 s"));
    Ok(())
}

#[test]
fn sensitive_fields_are_flagged_in_either_directory() {
    let tmp = tempfile::tempdir().expect("stage");
    let mut failures = Vec::new();
    for (tag, category) in [
        (0x013b, "owner/creator"),
        (0x8298, "owner/creator"),
        (0xa430, "owner/creator"),
        (0xa431, "serial number"),
        (0xa435, "serial number"),
        (0xa420, "image ID"),
        (0x0132, "timestamp"),
        (0x9003, "timestamp"),
        (0x9004, "timestamp"),
        (0x927c, "maker notes"),
        (0x9286, "free text"),
        (0x010e, "free text"),
    ] {
        for subdirectory in [false, true] {
            let mut tiff = b"II*\0\x08\0\0\0\x01\0".to_vec();
            if subdirectory {
                entry(&mut tiff, 0x8769, 4, 1, 26);
                tiff.extend([0, 0, 0, 0, 1, 0]);
            }
            let offset = if subdirectory { 44 } else { 26 };
            let kind = if matches!(tag, 0x927c | 0x9286) { 7 } else { 2 };
            entry(&mut tiff, tag, kind, 8, offset);
            tiff.extend([0; 4]);
            tiff.extend(b"PRIVATE\0");
            fs::write(tmp.path().join("one.jpg"), jpeg(&tiff)).expect("one isolated field");
            let (code, report) = capture(tmp.path(), &["."]);
            let expected =
                format!("\"one.jpg\" flagged: {category}\n1 inspected, 1 flagged, 0 incomplete\n");
            if code != 1 || report != expected {
                failures.push(format!(
                    "tag {tag:#06x}, EXIF subdirectory {subdirectory}, exit {code}: {report}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn png(tag: &[u8], body: &[u8]) -> Vec<u8> {
    let n = PNG.len() - 12; // place after IDAT, just before IEND
    let mut bytes = PNG[..n].to_vec();
    bytes.extend(
        u32::try_from(body.len())
            .expect("small chunk")
            .to_be_bytes(),
    );
    bytes.extend(tag);
    bytes.extend(body);
    bytes.extend(crc32fast::hash(&bytes[n + 4..]).to_be_bytes());
    bytes.extend(&PNG[n..]);
    bytes
}

fn webp(tiff: &[u8]) -> Vec<u8> {
    let pos = WEBP.windows(4).position(|w| w == b"EXIF").expect("EXIF");
    let mut bytes = WEBP[..pos + 4].to_vec();
    bytes.extend(u32::try_from(tiff.len()).expect("small EXIF").to_le_bytes());
    bytes.extend(tiff);
    let size = u32::try_from(bytes.len() - 8).expect("small WebP");
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    bytes
}

#[test]
fn clean_and_tagged_originals_are_unchanged_and_site_settings_are_ignored() {
    let tmp = tempfile::tempdir().expect("temporary site");
    let dir = tmp.path();
    fs::create_dir(dir.join(".env")).expect("unreadable as a file");
    let staged = dir.join("stage/about");
    fs::create_dir_all(&staged).expect("stage");
    for (name, bytes) in [
        ("plain.jpeg", JPEG),
        ("plain.png", PNG),
        ("rotated.webp", WEBP),
        ("zero-tail.webp", include_bytes!("fixtures/400.webp")),
        ("large-zero-tail.webp", include_bytes!("fixtures/2000.webp")),
        ("rotated.png", include_bytes!("fixtures/rotated.png")),
    ] {
        fs::write(staged.join(name), bytes).expect("fixture");
    }
    assert_eq!(
        run(dir, &["stage"], 0),
        "6 inspected, 0 flagged, 0 incomplete\n"
    );

    let tagged = jpeg(&tagged());
    let file = staged.join("one\n\x1b.JPG");
    fs::write(&file, &tagged).expect("tagged photo");
    let report = run(dir, &["stage"], 1);
    assert_eq!(report.lines().count(), 2);
    assert!(!report.contains('\x1b'));
    assert!(!report.contains("stage/"));
    assert!(report.contains("about/one\\n"));
    assert!(report.contains("GPS, free text, owner/creator, serial number"));
    assert!(report.contains("7 inspected, 1 flagged, 0 incomplete"));
    assert_eq!(fs::read(file).expect("original"), tagged);
}

#[test]
fn late_metadata_and_opaque_text_are_flagged_without_values() {
    let tmp = tempfile::tempdir().expect("stage");
    let dir = tmp.path();
    let xmp = app1(b"http://ns.adobe.com/xap/1.0/\0PRIVATE");
    let end = JPEG.len() - 2;
    fs::write(
        dir.join("late.jpg"),
        [&JPEG[..end], &xmp, &JPEG[end..]].concat(),
    )
    .expect("XMP");
    fs::write(dir.join("late.png"), png(b"eXIf", &tagged())).expect("GPS");
    fs::write(dir.join("tagged.webp"), webp(&tagged())).expect("WebP");
    // Big-endian TIFF with a single Artist field.
    let artist = b"MM\0*\0\0\0\x08\0\x01\x01\x3b\0\x02\0\0\0\x08\0\0\0\x1a\0\0\0\0PRIVATE\0";
    fs::write(dir.join("artist.jpeg"), jpeg(artist)).expect("artist");
    fs::write(
        dir.join("text.png"),
        png(b"iTXt", b"Title\0\0\0\0\0PRIVATE"),
    )
    .expect("text");
    let report = run(dir, &["."], 1);
    assert_eq!(report.matches("GPS").count(), 2);
    for category in ["XMP", "owner/creator", "PNG text", "5 flagged"] {
        assert!(report.contains(category), "{report}");
    }
}

#[test]
fn incomplete_beats_findings_and_never_follows_links() {
    let tmp = tempfile::tempdir().expect("stage");
    let dir = tmp.path();
    fs::create_dir(dir.join("outside")).expect("outside");
    fs::write(dir.join("outside/secret.jpg"), jpeg(&tagged())).expect("outside photo");
    fs::create_dir(dir.join("stage")).expect("stage");
    symlink("../outside", dir.join("stage/link")).expect("dir link");
    symlink("../outside/secret.jpg", dir.join("stage/link.jpg")).expect("file link");
    symlink("stage", dir.join("alias")).expect("parent link");
    fs::create_dir(dir.join("stage/child")).expect("child");
    fs::write(dir.join("stage/child/sample.jpg"), JPEG).expect("child photo");
    run(dir, &["alias/child"], 2);
    fs::remove_file(dir.join("stage/child/sample.jpg")).expect("remove sample");
    run(dir, &["alias/."], 2);
    let report = run(dir, &["stage"], 2);
    assert!(report.contains("0 inspected, 0 flagged, 2 incomplete"));
    assert!(!report.contains("GPS") && !report.contains("secret"));
    fs::write(dir.join("stage/inside.jpg"), jpeg(&tagged())).expect("inside photo");
    let report = run(dir, &["stage"], 2);
    assert!(report.contains("1 inspected, 1 flagged, 2 incomplete"));
    assert!(report.contains("GPS"));
}

#[test]
fn avif_checks_exif_and_xmp_without_disclosing_values() {
    let dir = tempfile::tempdir().expect("stage");
    let path = dir.path().join("still.AVIF");
    let plain = include_bytes!("fixtures/wide.avif");
    fs::write(&path, plain).expect("plain");
    run(dir.path(), &["."], 0);
    let extra = [plain.as_slice(), b"\0\0\0\x1fuuid0123456789abcdefPRIVATE"].concat();
    fs::write(&path, extra).expect("ancillary");
    assert!(run(dir.path(), &["."], 1).contains("application metadata"));
    let exif = tagged();
    let tags = heifer::MetadataPatch::new()
        .with_exif(heifer::MetadataAction::Replace(&exif))
        .with_xmp(heifer::MetadataAction::Replace(b"PRIVATE"));
    fs::write(
        &path,
        heifer::remux_metadata(plain, &tags).expect("metadata"),
    )
    .expect("photo");
    let out = run(dir.path(), &["."], 1);
    assert!(out.contains("GPS") && out.contains("XMP"), "{out}");
}

#[test]
fn missing_unsupported_damaged_and_oversized_are_never_clean() {
    let tmp = tempfile::tempdir().expect("stage");
    let dir = tmp.path();
    for args in [&[][..], &["."], &["gone"], &[".", "extra"]] {
        run(dir, args, 2);
    }
    let mut alias = b"II*\0\x08\0\0\0\x06\0".to_vec();
    for tag in 1..=6 {
        entry(&mut alias, tag, 2, 50_000, 86);
    }
    alias.resize(50_086, 0);
    let mut crc = png(b"eXIf", &tagged());
    let last = crc.len() - 13;
    crc[last] ^= 1;
    let mut duplicate = jpeg(&tagged());
    duplicate.splice(2..2, app1(&[b"Exif\0\0".as_slice(), &tagged()].concat()));
    for (name, bytes) in [
        ("bad.jpg", jpeg(b"PRIVATE")),
        ("offset.jpg", jpeg(b"II*\0\xff\xff\xff\xff")),
        ("truncated.jpg", JPEG[..JPEG.len() - 2].to_vec()),
        ("empty.jpg", vec![0xff, 0xd8, 0xff, 0xd9]),
        ("duplicate.jpeg", duplicate),
        ("alias.jpg", jpeg(&alias)),
        ("bad.png", crc),
        ("bad.webp", WEBP[..WEBP.len() - 2].to_vec()),
        ("broken-exif.webp", webp(b"II*\0\0\0\0\0")),
        (
            "incomplete.avif",
            include_bytes!("fixtures/wide.avif")[..260].to_vec(),
        ),
        (
            "disguised.png",
            include_bytes!("fixtures/wide.gif").to_vec(),
        ),
    ] {
        let path = dir.join(name);
        fs::write(&path, bytes).expect("fixture");
        assert!(run(dir, &["."], 2).contains("1 incomplete"), "{name}");
        fs::remove_file(path).expect("remove fixture");
    }
    fs::File::create(dir.join("huge.jpg"))
        .expect("sparse")
        .set_len(65 * 1024 * 1024)
        .expect("limit");
    assert!(run(dir, &["."], 2).contains("inspection limit"));
}
