# Darkroom

Darkroom serves a photography portfolio from a folder of photos. One Rust binary renders
six gallery layouts, a photo viewer, About and Contact pages. Browsing, sharing and
contact work with JavaScript disabled. Automatic gallery updates, zoom, slideshows,
favourites and remembering your place use bundled scripts. Favourites and saved
positions also need browser storage.
Fonts, styles and placeholder images ship with the site.

Run one container per portfolio. If you're coming from the Node image, read
[Upgrading from Node](#upgrading-from-node) before updating.

```
ghcr.io/tobechukwu-njoku/darkroom:latest     (linux/amd64, linux/arm64)
```

## Quick start

Use a folder containing **only photos you want to share**. The command below
turns on automatic galleries. Gallery settings control navigation and search
listings. Files outside those galleries can still be served under `/images/`.

```bash
mkdir -p photos config
docker run -d --name portfolio -p 127.0.0.1:8080:8080 \
  -v "$PWD/photos:/photos:ro" -v "$PWD/config:/config:ro" \
  -v portfolio-cache:/app/.cache \
  -e GALLERIES=auto \
  -e SITE_NAME="Ada Lovelace" \
  -e SITE_SLOGAN="Light, patience and a little luck" \
  -e ABOUT_CITY="London" -e ABOUT_COUNTRY="England" \
  -e SOCIAL_INSTAGRAM="https://instagram.com/your-handle" \
  ghcr.io/tobechukwu-njoku/darkroom:latest
```

Open http://localhost:8080. Create a folder such as `photos/Wildlife` and put
a photo inside. Darkroom replaces the demo galleries as soon as a gallery is ready.
For guided setup and a local preview, try [Darkroom Studio](#preview-changes-offline).
You can keep publishing from folders without it.
To work on unpublished galleries, [keep private drafts](#private-draft-galleries)
in a separate folder.
Before sharing, you can [check publication readiness](#check-publication-readiness).

For **Unraid**, [check a saved template offline](#check-a-saved-unraid-template)
before replacing it. Update the Darkroom image before applying the new template.
Older images may reject `inherit` or `unmarked` for `PROTECT_ORIGINALS`. Back up any existing
Darkroom template, then run this in the Unraid terminal.

```bash
wget -O /boot/config/plugins/dockerMan/templates-user/my-Darkroom.xml \
  https://raw.githubusercontent.com/Tobechukwu-Njoku/darkroom/main/unraid/Darkroom.xml
```

Select **Docker → Add Container → Darkroom**. Set **Var 01: Name** and check the **Photos** path.
For automatic galleries, enter `auto` by itself in **Var 17: Galleries** once.
Then add folders without changing any more settings.
Open **Advanced View** for more settings. The first choice in each dropdown is
the default. For appearance settings, `inherit` uses `/config/appearance.json`, then the
built-in default. Keep **Protect originals** on `inherit` to follow the file.
Choose `unmarked` to protect originals without a visible watermark, or `true`
to require a watermark. Choosing `false` makes originals public even if the
file protects them. If you want custom
gallery titles or taglines, add them as extra variables. Click **Apply**.

[Docker Compose](docker-compose.yml) shows two sites on loopback ports 8080 and 8081.
Create the photos and config folders for each, then run `docker compose up -d`.
Adjust the host binding if your proxy runs elsewhere.

### Check a saved Unraid template

Back up the saved XML somewhere private. It can contain mail credentials even
when the fields are masked. With the image you intend to use already downloaded,
run this on the machine holding the backup. Replace `my-Darkroom.xml` with your
saved filename and use the tag you plan to install.

```bash
cat my-Darkroom.xml | docker run --rm -i --pull=never --network=none --no-healthcheck \
  --read-only --log-driver=none \
  ghcr.io/tobechukwu-njoku/darkroom:latest check-unraid
```

The same command works with a local binary as `cat my-Darkroom.xml | ./darkroom check-unraid`.
Supply one UTF-8 Docker Manager template (up to 512 KiB, no DTD). The checker
reads standard input and compares it with the XML and settings built into that
version. It never fetches a template, loads your site, exports settings or
applies changes. Keep both the file and the report private. The report omits
values and custom labels, but its advice can reveal which features need review.

- **Error** means a setting or mapping conflicts with the current template.
  Fix it in **Docker → Edit → Advanced View** and check a fresh backup.
  **Config #** counts `<Config>` entries from one in file order, including paths
  and ports. It can differ from the number in a field label.
- **Review** flags possible old options and choices to confirm. **Note** explains
  precedence. Missing optional fields are listed separately. Keep intentional
  custom host ports, folders and extra settings.
- Exit status is `0` with no errors (there may be review items), `1` for
  conflicts and `2` if the check could not finish.

An empty dropdown can pass the entire option list. Select lowercase `inherit`
without surrounding spaces to follow `appearance.json`. Check **Protect originals** in particular.
Choosing `false` overrides file protection. Check the [protection rules](#watermarks-and-original-protection)
before publishing. Keep Config and Photo Cache separate from Photos even
when mounting galleries individually. The checker compares folder names lexically and expects
individual port and folder mappings. It cannot inspect extra Docker arguments,
symlinks, permissions, the contents of Config or a running container.

### Mounts and health

The image runs as **99:100**. Give that user read and directory traversal access to
`/photos` and optional `/config`. Give it write access to a separate `/app/.cache`
per site. A new named volume inherits the image's directory permissions. For a bind
mount, set ownership on the host first. If the cache is unwritable, check the logs
for a temporary cache under `/tmp`. Those files disappear on restart.

To use another identity, set Docker's `--user UID:GID`. Alternatively, start with
`--user 0:0` and pass positive numeric `PUID` and `PGID` in the process environment.
The binary drops privileges before reading `.env`. Invalid IDs or a failed drop stop
startup. Non-root starts ignore these variables.

The scratch image has **no shell**. Use `docker logs portfolio` and
`docker exec portfolio /darkroom --healthcheck`. Docker runs the same check against
`GET /healthz` on the configured port and expects HTTP 200 with `ok` and a newline.
Health indicates the server is answering, even while derivatives are being prepared.
If you supply `--app-root /site` for a custom `.env`, match it in the Compose healthcheck.

```yaml
healthcheck:
  test: ["CMD", "/darkroom", "--app-root", "/site", "--healthcheck"]
```

In Unraid, open the container's **Logs** to check which build started. For example,

```text
Darkroom version=1.2.3 revision=0123456789ab build-date=2026-01-02
Supports gallery layouts, photo captions, watermarks and publication checks
```

For Git tags like `v1.2.3` that follow [Semantic Versioning](https://semver.org/)
after the `v` prefix, Darkroom shows the version without the prefix and keeps
any prerelease and build metadata. Other CI builds, including those from
malformed version tags, show
their `sha-xxxxxxx` tag, even when pulled as `latest`. The revision identifies
the source commit. The reproducible build date is that commit's UTC date,
so rebuilding later keeps the same date. Local builds without image metadata
show `version=local revision=unknown build-date=unknown`. The capabilities
describe what the binary supports. Check your settings to see what's enabled.

Published images carry the same version in the `org.opencontainers.image.version`
label, with the full commit in `revision` and its UTC time in `created`. Update tools
and container dashboards can read these. To check a running container, use

```bash
docker inspect -f '{{index .Config.Labels "org.opencontainers.image.version"}}' portfolio
```

## Photos

### Private draft galleries

**Keep Drafts beside Photos, outside every folder the site can read.**
The folder name has no special meaning. Anything inside Photos may be public
by direct link, even if it's hidden from the menu, unlisted or watermarked.
An existing gallery called `photos/Drafts` still works like any other gallery.

1. **Set up once.** In Unraid, open **Docker → Darkroom → Edit** and check
   **Path 01: Photos**. In **Advanced View**, also check Photo Cache, Config
   and any extra paths. With the default paths, use your file manager to
   create `Drafts` alongside `photos` as shown below. Keep it private to
   your account and trusted devices. Never map Drafts or the parent folder
   into the site container, link files between folders or share Drafts
   through another web server.

   ```text
   /mnt/user/appdata/darkroom/
     Drafts/Wildlife/fox.jpg     private, no site mapping
     photos/Street/bus.jpg       public, mapped to /photos
     config/                     site settings
     cache/                      site cache
   ```

2. **Preview privately.** In a fresh tab of [offline Studio](#preview-changes-offline),
   open **Galleries → Choose Photos folder** and select **Drafts** on your
   computer or private file share. Choose **Browse portfolio → Wildlife** and try Desktop and
   Mobile. Studio reads the pictures locally. Keep exported settings outside
   the site too. Edits can include gallery names and filenames.
3. **Check the exports.** With Darkroom already downloaded, open the Unraid
   **Terminal** and run this one-off check. Adjust the source path if needed.
   It reads all of Drafts without starting a site, using the network or
   writing to your files. Give user `99:100` read and directory traversal
   access for the check.

   ```bash
   docker run --rm --pull=never --network none --read-only --no-healthcheck \
     --mount "type=bind,src=/mnt/user/appdata/darkroom/Drafts,dst=/drafts,readonly" \
     -e PHOTOS_DIR=/drafts -e GALLERIES=auto \
     ghcr.io/tobechukwu-njoku/darkroom:latest check-publication
   ```

   Alternatively, save [compose.drafts.yml](compose.drafts.yml) beside
   `Drafts` and run `docker compose -f compose.drafts.yml run --rm check-drafts`
   from that directory. Use this file on its own. Both examples use default
   site settings with automatic galleries, without your live config, cache
   or mail credentials. Expect advice about sample settings. Review the
   [report and exit codes](#check-publication-readiness), including any
   skipped files. Check visible details, metadata and `description.txt`
   yourself before sharing.
4. **Publish deliberately.** Put only the finished gallery in Photos,
   for example `photos/Wildlife/fox.jpg`. Direct links can work immediately.
   With [automatic galleries](#automatic-galleries), check the menu and
   `/sitemap` after refresh. For a fixed or curated site, update your gallery
   selection or links as usual. Darkroom never moves your files.
5. **Withdraw a gallery.** Move it out of Photos into private storage.
   Remove any other public copies, explicit links and published text.
   After the site refreshes, check the old links directly at the server.
   Direct image links and `/photo/…` share links should return **404**.
   A link like `/urban#photo-…` may still open the gallery. Check that
   it no longer shows the withdrawn photo. Restart if the site hasn't
   refreshed. A cached display copy alone cannot serve a missing original.
   Purge any proxy or CDN caches you control. Previous downloads, browser
   caches, saved favourites and shared previews may remain.

### Automatic galleries

With `GALLERIES=auto`, put photos directly inside each gallery folder.
Darkroom updates the menu, covers and links when you add or remove folders.

```
photos/
  Wildlife/fox.jpg
  Street Photography/01-market.jpg
  Iceland 2026/glacier.jpg
  about/me.jpg
```

**Upgrading?** Existing sites keep their gallery list. To switch, review
everything in your photos folder first. Set `GALLERIES` to `auto` alone
(`GALLERIES: auto` in Compose) and recreate the container. A `categories`
list in `content.json` takes precedence. Setting `autoScanFolders` to `false`
also disables discovery.

Built-in folders with photos keep their usual order, titles and layouts.
Other folders follow in name order using the Featured layout. For example,
`Street Photography` opens at `/Street-Photography`. Links keep the folder's
case. Unicode, punctuation and long names get a stable suffix so similar
names stay separate. Renaming a gallery folder changes its links.

Darkroom skips empty folders, nested folders, symlinks, reserved page names,
common system folders and names starting with `.`, `_`, `@`, `#` or `$`.
Keep `about/` for your profile photo. With original protection on, a gallery
appears once it has a display copy ready.

### Smart layouts

To let Darkroom choose a layout for each folder, set **Var 53: Smart layouts**
to **true** in Unraid and click **Apply**, or set `SMART_LAYOUTS=true` and
recreate the container. This works with both built-in and automatic galleries.
Choose **false** to return to the usual layouts.

Darkroom looks at the photos ready to show, after camera rotation. With at
least three photos, it chooses the first matching layout below.

- **Landscape** gives wide shots their own rows when more than half the
  photos are wider than tall, or at least a third are panoramas (2.35 times
  as wide as tall or wider).
- **People** pairs portraits when more than half the photos are taller than wide.
- **Featured** handles other mixes, including square photos.

The choice can change as you add or remove photos. Small sets, placeholders,
unknown dimensions and [filename flags](#built-in-galleries) such as `--full`,
`--isolate` or `--feature` keep the usual layout. A layout you set in
`appearance.json` or a `categories` list in `content.json` takes priority.
Photo order, links and original protection stay the same.

### Choose the home page

By default, visitors land in your first gallery. To let them choose from a
grid of photographs, set `HOME_PAGE=covers` and recreate the container.
In Unraid, open **Advanced View**, select **covers** under **Var 51: Home page**
and click **Apply**. Choose **gallery** to switch back.

The grid uses the same [gallery order and covers](#organise-galleries) as
the site map. Select a cover to open that gallery or the site name to return
home. With just one gallery, Darkroom opens it directly. An empty curated
gallery shows “No photos yet”. The usual placeholder and folder discovery
settings still apply.

### Offer a language choice

Set `MULTILINGUAL=true` and recreate the container. In Unraid, open **Advanced
View**, set **Multilingual Navigation** to **true** and click **Apply**.
Visitors can choose English, French, Spanish, German or Italian above the site
name or use the language code on an open photograph. Both work without
JavaScript. The default is off and keeps the English site unchanged.

Share the page address to share its language. For example, `/film?lang=fr`
opens Film in French. The other codes are `es`, `de` and `it`. English links
omit the parameter. Missing, unsupported or repeated language choices open
in English, as does `lang=en`. No cookie, browser preference or translation
service is used. If you cache HTML at a proxy, keep the query string in the
cache key. Enabling this builds five versions of each page and uses more
memory. The XML sitemap keeps the default links.

The language choice covers navigation, page headings, common controls and
the contact form. Field errors, unavailable photo notices, delivery failures
and the thank-you page use the selected language even without JavaScript.
Choose a language before typing a message. Switching loads a new page and
keeps a single photo enquiry, but discards form drafts and does not carry a
list of favourites in the address.

Your own text stays as written unless you [add translations](#translate-your-portfolio-text).
The viewer, thumbnail announcements, favourites list and photo links use
the current page language. Previous, next, close, share and enquiry links
work without JavaScript. With JavaScript, Resume, zoom, slideshows, the
thumbnail grid and exhibition controls use the same language. Share keeps
the photograph and language and leaves out unrelated query parameters.
Notification emails and their links still use English.

### Translate your portfolio text

With `MULTILINGUAL=true`, you can translate as little as one field. Keep
English in the usual settings. To edit translations offline, open
[Darkroom Studio](#preview-changes-offline).

1. Open the right site or profile and import its appearance settings. Choose
   **Translations → Open content.json** and select your current file. Choose
   **Start new** only if the site has no `content.json`. Installing a new
   file replaces the entire old one, including curated galleries.
2. Choose French, Spanish, German or Italian and **Site and About**,
   **Gallery** or **Photo**. The English column shows available base text,
   including Studio photo edits. Check environment settings, folder
   introductions and embedded captions separately. Pick imported gallery
   IDs and filenames or enter them exactly. **Use English** clears one
   translation. Clearing the field by hand has the same effect. Studio
   resolves local photo paths to filenames and keeps the original paths
   in the download.
3. **Done** keeps your work in this tab. Use **Download content.json**
   before switching sites, opening a bundle, resetting or closing Studio.
   Verify the download. Keep a separate private copy for each site.
   To save it with the site, use a [complete backup](#make-a-complete-backup).
   Ordinary saves and Studio bundles exclude it. Closing Translations while a file is
   opening cancels the import. The earlier draft stays open for download.
4. Back up the original and put the new file in your private Config folder.
   Enable `MULTILINGUAL=true`, restart Darkroom and check the actual pages.

Studio accepts UTF-8 JSON up to 1 MiB. It preserves other supported fields
including About, social links, contact details, gallery order and photo
settings. It rejects unsupported fields, duplicate keys, invalid types and
control characters such as tabs instead of dropping data. Keep credentials
in the environment and store downloads outside your photo folders.

To edit the file by hand, add a top-level `translations` object to
`/config/content.json` in the private Config folder. If you have no file,
save this example there and adapt it. You can keep using photo folders
without listing galleries or photos in `categories`.

```json
{
  "translations": {
    "fr": {
      "name": "Atelier du port",
      "slogan": "Au bord de la mer",
      "about": { "bio": "Je photographie la côte.", "location": "Londres" },
      "galleries": {
        "film": {
          "title": "Argentique",
          "tagline": "En chemin",
          "introduction": "Une promenade sur la jetée.",
          "photos": {
            "boats.jpg": {
              "caption": "Aube",
              "description": "Le port au lever du soleil.",
              "alt": "Deux voiliers rouges devant la jetée"
            }
          }
        }
      }
    },
    "it": { "galleries": { "film": { "title": "Pellicola" } } }
  }
}
```

Use `fr`, `es`, `de` or `it`. Save as UTF-8 JSON, restart Darkroom and open
`/film?lang=fr` to check the result. Use the exact gallery ID from its link
and the filename as it appears on disk, including spaces and the extension.
Only a unique published photo with that name in that gallery gets the text.
Update the entry if you rename or reuse a file. The ID, photo links and
display order stay the same in every language.

- `introduction` translates a [published folder introduction](#add-a-gallery-introduction).
  A gallery's `description` sets search and link preview text separately.
- A photo's `caption` is its short title under the picture. Its `description`
  is the longer viewer caption. Write `alt` for someone who cannot see the photo.
- Omitted or blank translations keep the usual value for that field, including
  Studio edits and [enabled JPEG text](#use-titles-and-captions-from-lightroom).
  An explicit alt still wins over a translated caption. Without one, Darkroom
  uses the usual fallback with the translated text.

Review every translation before publishing. Text can appear in pages,
search results and shared previews even when originals are protected.

### Add a gallery introduction

Save a short plain-text introduction beside the photos, for example
`photos/film/description.txt` (UTF-8, up to 2,048 bytes). **Review all existing
`description.txt` files first.** One switch publishes them across the site,
below each gallery's tagline and in search and link previews.

Set `SHOW_GALLERY_INTROS=true` and recreate the container. In Unraid, open
**Advanced View**, choose **true** for **Var 49: Show gallery introductions**
and click **Apply**. After that, edit or delete the file to update the gallery
automatically.

The gallery must show a photo directly from that folder. Placeholders don't
count. For a custom gallery, use the folder matching its ID. A gallery
`description` in `content.json`, even an empty one, keeps its existing
behaviour and blocks the file.
Darkroom ignores blank, unreadable, invalid or oversized files and symlinks.

### Built-in galleries

Leave `GALLERIES` unset to use these six galleries, or list the IDs you want
in display order, for example `GALLERIES=film,urban`.

```
photos/
  about/me.jpg
  featured/  01-heron.jpg  02-coast--full.jpg
  fauna/     ...
  people/
  landscape/
  urban/     07-tower--isolate.jpg
  film/      03-roll--feature.jpg
```

- Number photos to set their default file-name order (`01-`, `02-`, …), or
  [sort by date](#photo-order).
- In a fixed list, real photos replace placeholders in each gallery. Set `SHOW_PLACEHOLDERS=false`
  to hide empty galleries. If all are empty, placeholders keep the site visible.
- To choose a gallery cover, [pick a thumbnail offline](#organise-galleries)
  or name a photo `cover.jpg` before uploading it. A thumbnail choice takes priority.
  Any supported image format works, including `Cover.PNG`. The first published
  match in the default gallery order wins. Choosing a cover leaves the
  photo sequence alone.
  The site map (`/sitemap`), gallery link previews and automatic colour theme
  use the same cover. Without a match, Darkroom picks the landscape photo
  closest to 3:2, breaking ties in the default gallery order, or the first
  photo if there are no landscapes. A custom photo order keeps that cover.
  Set a [focal point](#organise-galleries) to adjust the crop on the home
  page and site map. The viewer keeps the whole photograph.
- Add a layout flag to the file name, before the extension:
  - `--full` (Featured): give a photo its own row, sized to fit the screen
  - `--isolate` (Urban): set apart on its own with breathing room
  - `--feature` (Film): singled out with extra negative space

**Remove sensitive metadata such as GPS coordinates before upload.** Visitors can
download the original files by default. Treat the entire photos directory as public.
See [Watermarks and original protection](#watermarks-and-original-protection)
to serve only display copies with or without a visible watermark.

By default Darkroom can show JPEG, PNG, WebP and GIF originals immediately.
It prepares display copies of JPEG, PNG, WebP, still AVIF, HEIC/HEIF and JPEG XL photos in the
background as WebP and then AVIF. Requested
widths are 400, 800, 1200, 1600, 2000 and 2400 px with a 2400 px height limit
and no enlargement. GIFs, inputs above 128 MiB or 100 megapixels and failed
decodes receive no copies. Only display copies have metadata stripped.

**Optional JPEG XL output** is off by default. Set `JXL_OUTPUT=true` in
the container environment or choose **JPEG XL Output** in Unraid's Advanced
View and recreate the container. Keep using the same photo folders. Darkroom
adds lossless JPEG XL copies of the resized, colour-converted display pixels
after WebP and AVIF. Watermarks and original protection apply as usual.
Supporting browsers can choose JPEG XL. Other browsers keep the existing
choices. Zoom upgrades and shared previews stay unchanged.

This adds background work and cache space, and lossless copies can use more
bandwidth. Photos that need no responsive copies and sizes with a one-pixel
side get no JPEG XL copy. For a photo with a responsive set, Darkroom also
encodes the final step when it fits the original dimensions. Set the option
back to `false` and recreate the container to remove the managed JPEG XL
copies and reuse verified WebP and AVIF files. This switch has no effect on
reading `.jxl` originals.

Drop **still AVIF, HEIC, HEIF or JPEG XL** files into the same folders as other photos. Darkroom
waits for a verified WebP before showing each one, even for a tiny About
portrait. Refresh the page after processing. Browsers that support WebP
can display these photos without a native decoder for the source format or JavaScript. Shared previews
and the site map use WebP too. Zoom can load a larger WebP up to 3840 px
on the long side. If conversion fails, the photo stays off the pages.
The original file, name and photo ID stay intact. Direct `?original` links
still expose the file and its metadata unless you enable original protection.

Display copies use **8-bit SDR sRGB**. Darkroom converts supported RGB ICC profiles
(including Display P3 and Adobe RGB) before resizing or watermarking. For 16-bit
RGB and RGBA PNGs it converts at 16 bits per channel before rounding to 8 bits.
Alpha stays separate from the colour transform. Colours outside sRGB can clip.
For PNGs, full-range RGB cICP declarations for sRGB, linear sRGB and Display P3
take precedence over an embedded ICC profile in either chunk order. Untagged
photos are treated as sRGB. Gamma and chromaticity chunks alone do not select
a colour space.

For **still AVIF**, use a single AV1 frame as the primary image, optionally
with an alpha plane of the same size. Darkroom applies the clean aperture,
rotation and mirror once and fits non-square pixels inside the cropped size.
It converts 8-, 10- and 12-bit samples before rounding. An embedded RGB ICC
profile takes precedence for colour conversion. Otherwise Darkroom uses
the AVIF colour declaration and the AV1 frame's colour information. Supported
SDR inputs include sRGB, linear sRGB, Display P3 and BT.2020.

AVIF sequences, layered images, derived grids, unsupported colour signals
and files with external image data cannot produce copies. Export a flat SDR
still instead. The AVIF decoder limits metadata to 4 MiB and budgets 512 MiB
for decoded pixel planes, counting the coded dimensions before cropping.
This can exclude large photos even below 100 megapixels. Compressed data
and decoder working memory are separate.

For **HEIC and HEIF** (`.heic` or `.heif`), use an 8- or 10-bit SDR HEVC
still. Darkroom reads the primary picture or a single grid of matching HEVC
tiles, including cropped edge tiles and grid descriptions stored in `idat`.
It applies the primary clean aperture, rotation and mirror once. EXIF
orientation doesn't rotate the result again. It converts Display P3 and other
supported SDR colours using the RGB ICC profile first, then the container
colour declaration and HEVC stream information. Depth and gain maps do not
change the SDR picture.

The same 4 MiB metadata and 512 MiB decoded pixel budgets apply, counting
the canvas and one tile at a time. A grid can have up to 1,024 tiles of
up to 4,194,304 coded pixels each. A single HEVC picture can have up to
26 million coded pixels. Sequences, alpha planes, nested grids, individually
transformed tiles, conflicting tile profiles and HDR primary pictures are
unsupported. HEIF is a container and can also carry other codecs. Use a
JPEG or PNG export if a photo won't convert.

For **JPEG XL** (`.jxl`), use a single full-frame SDR still. Darkroom reads
raw codestreams and containers with a complete or split codestream. It
applies the image orientation once and converts supported colours, including
Display P3, linear sRGB and RGB ICC profiles, before rounding to 8 bits.
Integer samples up to 16 bits and one straight alpha channel are supported.
Export a flat still without animation, preview frames, layers, additional
channels or premultiplied alpha.

JPEG XL decoding runs serially within each worker. The limits are 26 million
pixels, 32,768 pixels per side and 4 MiB for a colour profile. The output and
tracked decoder buffers share 512 MiB per worker. Compressed data and other
decoder working memory are separate. A complex image can exceed the memory
budget even within the pixel limits.

Darkroom does not tone-map HDR. Unsupported PNG cICP signals such as PQ and
HLG prevent display copies. Where ICC supplies the colour space, an unsupported
or unreadable detected profile also prevents copies. The original remains
available by default. With original protection enabled the photo stays
unavailable until a usable copy exists.

**Before upgrading**, stop each site and back up its complete cache directory,
including `manifest.json`, separately from the photos and configuration.
Darkroom regenerates copies of PNGs with embedded ICC profiles (including
8-bit PNGs) and affected cICP declarations. Photo links stay the same.
Protected photos can be temporarily unavailable while copies regenerate.

**To roll back**, stop the upgraded site. Older versions cannot read a
manifest containing the new colour field or the enabled JPEG XL output flag.
Point the older version's
`CACHE_DIR` at a separate directory restored from that site's pre-upgrade
backup, or use a fresh empty cache dedicated to that site. With a fresh
cache, protected photos stay unavailable until their copies are ready.
Keep the upgraded cache, originals and configuration intact.

Give each site a separate, writable, persistent `CACHE_DIR` outside `PHOTOS_DIR`.
Darkroom resumes from `manifest.json`. When several widths fit a tall photo to
the same dimensions, Darkroom generates that size once per format. It removes
existing identical copies only when it has verified the first size for the
same photo and format. Watermarked and protected copies are excluded
from this deduplication.

When you remove or replace a photo or change the protection mode or watermark, Darkroom cleans
up matching files from the old manifest once it can confirm the change.
Cleanup skips unlisted files, links, temporary files and old Node caches
whose names alone cannot prove ownership. If an encode finishes just before
a crash and the manifest was never updated, retrying that encode can replace
the unlisted file at its exact generated destination.

Look for `verified photo cache usage` in the container logs at startup and
when the encoding queue empties with changed totals. `files` and `bytes`
cover the current verified WebP, AVIF and optional JPEG XL copies, including zoom copies.
These are file lengths. The total excludes originals, the manifest, unverified
files and filesystem overhead.

To limit background encoding on a shared server, set `RESOURCE_PROFILE=low-power`
for one worker. The default `balanced` uses two workers. Choose `performance`
for four if you have CPU and memory to spare. These settings leave photo
quality and image safety limits unchanged.

In Unraid, choose **Var 52: Resource profile** and apply the change. If you
already have a number in **Var 30: Encode Concurrency** under **Advanced View**,
even the previous default of `2`, it overrides the profile. Select `profile`
there to use Var 52. In Compose, remove the numeric `ENCODE_CONCURRENCY`
override or set it to `profile` and recreate the container.

In the container logs, look for `scanning photo folders` and then
`photo processing`. Each update describes the current scan, including
copies verified from an earlier run. For example, `discovered=10 processed=7
skipped=2 remaining=1` means one photo still needs work.

- `discovered` counts visible image files across the photo folders.
- `processed` counts photos with every required copy verified. `skipped`
  counts files with no work scheduled for this scan, such as small originals,
  unsupported formats and files still being written.
- `remaining` includes photos with failed or missing copies. Darkroom retries
  missing copies automatically. `variants_ready` and `variants_required` count
  individual copies by size and format, including zoom copies.

Larger batches report progress in steps. Unchanged scans stay quiet.

### Mobile panorama previews

By default galleries show the entire photograph. For taller previews on portrait
screens narrower than 700 CSS pixels, set `MOBILE_PANORAMA=true` and recreate
the container. In Unraid, open **Advanced View**, choose **true** for
**Var 50: Mobile panorama previews** and apply the change.

Photos at least 2.35 times as wide as they are tall get a 3:2 crop in the
gallery. It uses the [focal point](#organise-galleries) you set in Studio,
or the centre by default. In Film, these previews take a row of their own. Tap **View full
panorama** or focus the photo and press Enter to see the entire composition,
even with JavaScript off. Landscape screens and wider galleries keep the usual layout.

### Offer selective downloads

Download links are off by default. To choose them offline, open **Downloads**
in [Darkroom Studio](#preview-changes-offline).

1. Open the site’s current `downloads.json` to keep its other choices.
   **Start new** begins with all links off. Installing a new file replaces
   every previous selection.
2. Choose a gallery and its default, then select a filename to override it.
   Studio lists imported choices, local gallery settings, folder previews
   and names from the open `content.json`. You can also enter the exact
   gallery ID from the site map and filename including extension.
   **Off** keeps one photo out even if the default changes. **Use gallery
   default** removes its override. **Withdraw whole gallery** removes the
   default and every override for just that gallery.
3. Check the possible links. Preview your server’s `PROTECT_ORIGINALS`
   setting and whether a valid `watermark.png` is installed. Blank or
   `inherit` uses the protection choice in **Protect**. Setting `false`
   makes originals public even with a protected appearance file. A watermark
   alone limits download links to web copies but leaves direct original
   URLs public. These previews leave your saved choices intact. An
   `original` choice can expose metadata if protection or a mark is removed.
   Studio shows **unavailable** for a selected GIF whenever a web copy
   would be required. For other photos, the server still has to verify a
   distinct WebP for web links. An override matching more than one published
   photo in a gallery suppresses links for all those matches.
4. Choose **Download downloads.json**, check the saved file and keep it
   private. **Done** keeps the draft in this tab. Save separately before
   switching sites, resetting or closing Studio, or include it in a
   [complete backup](#make-a-complete-backup). Back up the previous file and replace it in
   Config. Verify the published links after background processing.

To offer a web copy of one photograph by hand, save this as
`downloads.json` in the Config folder.

```json
[
  {"gallery": "film", "photos": [{"file": "Sunset.jpg", "mode": "web"}]}
]
```

Set `DOWNLOADS=true` and recreate the container. In Unraid, choose **Advanced
View → Selective Downloads → true**. Open the photo in the viewer and use
the down arrow to save it. With a keyboard, Tab to the download link and
press Enter. This also works without JavaScript.

For a whole gallery, set a `default`. Individual choices take priority.
This example offers web copies in Film except for one original and one
photo without a link. Other galleries have no links.

```json
[
  {
    "gallery": "film",
    "default": "web",
    "photos": [
      {"file": "Poster.jpg", "mode": "original"},
      {"file": "Preview.jpg", "mode": "off"}
    ]
  }
]
```

- `web` offers a metadata-stripped WebP up to 1200 × 2400 pixels, without
  enlargement. Refresh after background processing. If no verified copy
  is available, including for GIFs, there is no link.
- `original` offers the uploaded file **including embedded metadata such as
  GPS coordinates**, even with camera settings hidden. Both protection
  modes and any active watermark limit links to web copies. A marked site
  uses its watermarked WebP.
- `off` is the default. Hiding links cannot prevent visitors saving
  displayed images. Direct original URLs remain public unless you enable
  [original protection](#watermarks-and-original-protection).

Use JSON objects with named fields, one per gallery and one per filename
within it. Write each mode as a string (`"web"`, `"original"` or `"off"`).
Positional arrays and repeated fields disable all links. A filename
override matching several published photos with the same name disables
their links. Only published local photos qualify. Gallery defaults include
future additions, and filename choices apply to replacements under that
name. Old links cannot fetch a different photo.

To withdraw a selection, edit the file or delete it to remove all links.
Darkroom checks the file on each download and updates pages on rescan.
An invalid file or one larger than 64 KiB disables all links. Replace the
file in one step to avoid publishing intermediate edits.
If a small photo needs a separate WebP just for downloads, Darkroom caches
it separately. Enabling or withdrawing that link leaves the gallery’s
display formats and native detail unchanged. Enabling `JXL_OUTPUT` adds
JPEG XL display copies only. Web downloads still use WebP and wait for
the verified copy, including any watermark.

### Photo order

Keep `filename` for the usual order (`2.jpg` before `10.jpg`). To change it,
choose **Var 48: Photo order** in Unraid's advanced settings or set
`PHOTO_ORDER` in the site's environment and recreate the container.

- `newest` and `oldest` use the last time each file was modified. Copying or
  editing photos can change this time.
- `date-taken` puts the latest shots first using the camera clock to the second
  (EXIF `DateTimeOriginal`, without time zone conversion). Darkroom checks local
  JPEG, PNG, still WebP, AVIF, HEIC/HEIF and JPEG XL photos within the [inspection limits](#check-metadata-before-publishing).
  Photos with missing, invalid or unreadable dates come last in filename order.

Ties use filename order. This sorts folder photos within each gallery.
Photos listed in `content.json` come before those folder photos. To put
specific pictures ahead of both, [arrange them in Studio](#organise-galleries).
Sorting works with
`SHOW_EXIF` off and adds no dates to the page. Downloadable originals still
contain their embedded metadata.

### Help people find your photos

Give photos descriptive filenames. Darkroom turns `01-red-fox-in-winter.jpg` into
“Red fox in winter” for screen readers, leaving out the ordering number and
layout flags. Gallery pages include a description and structured data about
the photographs and their creator. The About page uses your biography.

Once you have a domain, set `PUBLIC_URL=https://photos.example` with your own
public address and recreate the container. Use HTTP or HTTPS and an optional port.
Leave out paths, login details, queries and fragments. Darkroom uses this address
even behind a proxy and ignores incoming host and forwarding headers for these links.

With this setting, `/robots.txt` points to `/sitemap.xml`, which lists each gallery
once, up to 1,000 distinct published photos per gallery, About and the HTML site
map. The first gallery uses `/` as its canonical address unless the cover grid
is showing. Then the grid has its own entry at `/` and every gallery uses its
named path, including the first. Contact forms, confirmation
pages, placeholders and profile pictures aren't listed as photos. Keep private
files outside the photos folder. A sitemap doesn't control access.

Without a valid address, canonical and photo links stay relative to the site root.
Descriptions and structured data still work. Darkroom omits both crawler files
and logs a warning for an invalid address. Visitors can always use `/sitemap`.

### Link previews

With `PUBLIC_URL` set, sharing a gallery gives messaging apps the gallery title,
photographer, a short description and the cover from the site map.
Sharing the cover grid uses the first available published cover.
For an individual photograph, choose **Share** in the viewer. Darkroom uses
that photograph and its description, caption or alternative text. It provides
Open Graph and large-image card tags without contacting any sharing service.
Apps decide how to display previews and may cache them.

Photo links include the stable photo ID in the path so an app can read it
without the `#` fragment. After moving to another photo, choose **Share**
again to share the new selection. A removed or replaced photo returns
“Not Found” at its old share address. Existing gallery links with just a
fragment still open the viewer. Without a valid public address, Darkroom
keeps those links and omits the preview tags.

### Print a QR code

For a gallery card, copy the address of the published gallery. For a print
label, open the photograph and copy the link from **Share**. Keep the whole
address, including any `#photo-…` ending. Anyone with the code can read
the link. Leave out passwords, private tokens and unpublished addresses.

1. Open [Darkroom Studio](#preview-changes-offline) and choose **QR code**.
   You can skip setup and import.
2. Paste one complete HTTP or HTTPS link and choose **Create QR code**.
   Studio checks the format offline. It can't confirm the page is public or
   still exists. For links over 512 UTF-8 bytes, try the gallery address.
3. Check **Destination**, then choose **Download QR PNG**. Place
   `darkroom-qr.png` on your card or label. Keep it square with the full
   white border. Scan a proof at the final size with a phone and check it
   opens the intended gallery or photograph before printing the batch.

Closing the dialog clears the link. Studio keeps it out of configuration
files. A printed code always points to the same address, so check your
labels again if you move or replace a photograph.

### Check publication readiness

Run this optional check after copying your photos and before opening your
site to visitors. On **Unraid**, open **Terminal** and run the following
command with your container name in place of `Darkroom`.

```bash
docker exec Darkroom /darkroom check-publication
```

This reads the container’s environment and mounted files as Darkroom would
at startup. **It cannot verify original protection on the running site.**
For example, editing `appearance.json` changes the next check immediately,
but the server keeps its previous settings. Restart Darkroom after changing
protection settings. If you changed container variables, apply the changes
in Unraid to recreate the container.

**Files in a live Photos folder may already be public.** To check privately first, use
the [isolated draft check](#private-draft-galleries). On
Linux you can also run `rust/target/release/darkroom check-publication`
from your site folder. Use the same `--app-root` before the command if
you set one at startup. Leave the folders unchanged during the check.

The command reads the usual settings, including the optional `.env`, Config
folder and contact settings. It checks the **whole Photos folder**, including
files outside selected galleries. It prints counts and advice without photo
names, addresses or setting values. It starts no server, makes no network
requests, sends no mail and changes neither the photos nor the cache.
It does not control what gets published.

**Exact duplicates** are groups of photos with identical file bytes anywhere
in Photos, including outside selected galleries. Three paths with the same
photo count as one group, three photos in groups and two extra copies.
Different edits, metadata or compression can make similar pictures distinct.
Using the same path in two galleries counts only once.

To see which files match, run this command **in a private terminal**.

```bash
docker exec Darkroom /darkroom check-publication --duplicates
```

This adds a sorted list of matching paths relative to Photos, grouped by
content. Keep this output private. Names are quoted and special characters
such as line breaks are escaped. The default report and `--html` omit paths.
Use one option at a time. Repeated photos may be intentional. Check gallery
settings and existing links before moving anything. Darkroom never moves
or deletes duplicates.

The comparison uses photos that pass the quality check, including small
photos. It uses a digest to find candidates and compares their bytes before
counting a match. In addition to the quality limits below, it checks up to
64 GiB of photo data and stores up to 16 MiB of relative path text in memory.
If a file fails inspection, a comparison fails or a limit is reached, the
counts may be partial. Fix access or export problems and check again. If
you split the folder into smaller batches, matches across batches won't show.

**To save a private HTML report**, add `--html` after `check-publication`.
The command prints a complete web page to standard output. Your shell can
save it as a file. Use a private folder **outside Photos, Config, web roots
and shared or synced folders**. The report can reveal which protections
are in place. Keep printed copies private too.

For example, on a Linux computer with a private home folder and access to
your Docker container, run these lines together. Replace `Darkroom` with
your container name. The first line creates a new private folder so you
won’t overwrite an earlier report.

```bash
folder=$(mktemp -d "$HOME/darkroom-report.XXXXXXXX") &&
  echo "Open $folder/report.html" &&
  docker exec Darkroom /darkroom check-publication --html > "$folder/report.html"
```

Open the file at the printed path in your browser to read or print it
offline. The file is on the computer running the command. It needs no
scripts, internet connection or running site. The same findings and exit
codes apply in both formats. Even if the command returns `1` or `2`, read
the report. If the file is empty, check the terminal for an error.

Read the **portfolio health report** from the top. Check what visitors could
download, fix confirmed problems and finish any incomplete checks. Then review
the remaining findings. A metadata flag can be as ordinary as a date or a
credit. Check GPS tags for private locations before sharing.

The screen reader check counts potential gallery entries that would get only
a position and gallery name. It uses inspected local photos, skips placeholders
and considers your own text and enabled JPEG captions. It cannot judge whether
the words describe the picture. [Describe the subject](#describe-a-photo-for-screen-readers)
in a new export’s name or add alternative text without changing an existing link.

| Exit | What to do |
|---|---|
| `0` | No findings in these checks. Preview the site and confirm you want to share everything in Photos. |
| `1` | Review the advice or findings. Small images and duplicate photos can be intentional. Replace broken exports and remove any private metadata. |
| `2` | The check could not finish, the settings prevent startup or no photos were found. Fix these gaps and run it again, even if other findings are listed. |

Contact is optional. Leave the three contact fields blank to keep it off.
The check looks for missing settings and address errors. It cannot verify
passwords or delivery. Test the form yourself before relying on it.

**Without original protection, visitors can download originals with their
metadata**, even when display copies have a watermark. With [watermarked
or unmarked protection](#watermarks-and-original-protection), visitors can
save the display copies. Export GIFs as JPEG, PNG or WebP for these modes.
Review public captions and camera details too.

The gallery check looks for potential photos. It does not render pages,
verify curated links, test cache access or confirm that derivatives are
ready. For details run `/darkroom check` privately for settings or use the
[quality](#check-photo-quality-before-publishing) and
[metadata](#check-metadata-before-publishing) commands below for individual
files. Their inspection limits apply here too. The quality and metadata
passes each inspect up to 100,000 entries. The preliminary gallery discovery
at startup has no such entry limit. A text sidecar, hidden entry or unsupported
format can make the privacy check incomplete.

### Check photo quality before publishing

Optional, for a private staging folder **outside your live Photos folder**.
Finish copying first and leave it unchanged during the check. On Unraid, open
**Terminal** and replace the example path with your staging folder. Give the
container user read access to files and read and execute access to folders.

```bash
docker run --rm --network none --read-only --no-healthcheck \
  --mount "type=bind,src=/mnt/user/staged,dst=/photos,readonly" \
  ghcr.io/tobechukwu-njoku/darkroom:latest check-quality /photos
```

On Linux you can also run `rust/target/release/darkroom check-quality ./staged`.
Keep the report private. It lists relative filenames. The check reads no site
settings, writes no cache and never changes files or what gets published.

- **Small** means below 800 px on the **long edge**. This is advice for a sharper
  viewer image. Keep intentional small exports or export again from the original.
- **Unreadable or corrupt** means check permissions, finish copying or re-export.
- **Unsupported** includes common camera raw and TIFF files or a recognised
  format with the wrong extension. Export a JPEG, PNG or WebP copy.

Exit `0` means no findings, `1` means review the advice or problems, and `2`
means incomplete or no photos found. The check skips hidden entries, links,
special files and unrelated extensions. It walks up to 16 subfolder levels and
100,000 entries, inspecting one file at a time up to 64 MiB and 50 megapixels.
A PNG with more than 4,096 chunks exceeds the inspection limit. Try a smaller
export or a different PNG encoder.
It tries to decode JPEG, PNG, still WebP, AVIF, HEIC/HEIF and JPEG XL. Inspection of
AVIF, HEIC/HEIF and JPEG XL files uses a 256 MiB decoding budget. GIF and animated WebP get structure checks
only. Some damage can go undetected. Review your photos and
run the separate metadata check below for privacy.

### Check metadata before publishing

Export copies to a private staging folder **outside the served photos directory**.
Finish copying before you run the check and leave the folder unchanged until it exits.
Give the image user read and traversal access. With the image available locally, run

```bash
docker run --rm --network none --read-only --no-healthcheck \
  --mount "type=bind,src=$PWD/staged,dst=/photos,readonly" \
  ghcr.io/tobechukwu-njoku/darkroom:latest check-metadata /photos
```

On Linux you can also run `rust/target/release/darkroom check-metadata ./staged`.
The command requires an explicit directory. It reads no site settings or mail
credentials, starts no server, writes no cache and never changes your files.
Normal serving skips this check. **Without original protection, visitors can
download originals with their metadata.** Review flagged files, export fresh copies with private
fields removed and recheck before publishing.

The report includes relative filenames and categories only. Keep it private if
filenames identify people or places.

| Exit | Meaning |
|---|---|
| `0` | All files inspected. No listed categories found. |
| `1` | All files inspected. One or more need review. |
| `2` | Incomplete, even if other files were flagged. Check the errors and inspect any skipped files separately. |

The check walks subfolders and inspects JPEG (`.jpg`, `.jpeg`), PNG, static
WebP, still AVIF, HEIC/HEIF and JPEG XL. It flags EXIF GPS, owner, artist, copyright, body and lens serial numbers,
image IDs, timestamps, descriptions, comments and maker notes. It flags whole
blocks such as XMP, IPTC/Photoshop, JPEG comments and PNG text without interpreting
the contents. For JPEG XL it also checks compressed EXIF, flags frame and
channel names and reports unrecognised boxes as application metadata.
Presence alone can trigger a warning.

An empty folder, hidden entries, links, unreadable files, unsupported formats
(including GIF), malformed metadata or an inspection limit give exit
`2`. Limits include 16 subfolder levels, 100,000 entries, 64 MiB per file,
4,096 segments or chunks and one EXIF block up to 256 KiB with bounded field
counts. Some valid WebP exports end in zero bytes that can also indicate an
unfinished copy. For these still photos, the offline check can decode a lossy
VP8 frame up to 50 megapixels and 32 MiB of compressed frame data. If it
cannot confirm the frame, the report is incomplete. Check a finished export
outside the watched folder before moving it into Photos.

The check examines container structure and common metadata. It does not
validate every pixel or search embedded thumbnails, colour profiles, arbitrary
private fields or visible details in the picture. Exit `0` cannot guarantee
privacy.

### Describe a photo for screen readers

Before uploading a new photo, give it a short name that says what you see.
For example, `03-heron-landing-on-a-pier.jpg` becomes “Heron landing on a
pier”. Darkroom leaves out the order number and layout flags. For a camera
name like `IMG_1234.jpg`, it gives the position and gallery instead, such as
“Photo 2 of 5 in Wildlife”. That helps visitors find the photo, but only you
can describe what it shows.

To keep an existing photo link, leave the filename alone. Use
[Edit text in Studio](#edit-photo-text) or add
`"alt": "A heron spreads its wings as it lands on a wooden pier"` to the
[photo entry in content.json](#converting-contentjs-to-contentjson), or use
the optional JPEG captions below. Check that the text is safe to share.

### Use titles and captions from Lightroom

This is **off by default**. Before turning it on, review **Title** and
**Caption** in all your JPEG exports. These fields can include private notes
or locations. They become public even when originals are protected and may
appear in search results and link previews.

1. Export a JPEG with Title and Caption included. Drop it into a gallery folder.
2. Set `SHOW_PHOTO_CAPTIONS=true` and recreate the container. In Compose add
   `SHOW_PHOTO_CAPTIONS: "true"` under the site's `environment`. In Unraid open
   **Advanced View**, choose **true** for **Var 47: Show photo captions** and
   click **Apply**.
3. Open the gallery. Title appears under the photo. Open the viewer to see
   Caption as the longer description. No extra files are needed.

Darkroom reads only XMP `dc:title` and `dc:description` (the `x-default` entry
or plain text) for the primary photo. Only JPEGs without detectable XMP use
IPTC Object Name (2:05) and Caption/Abstract (2:120) from Photoshop metadata.
Even damaged XMP prevents fallback to an older IPTC copy. Use UTF-8 text up to
256 bytes for the title and 2,048 for the description. The inspection limits
above apply. Sidecars, extended packets and other image formats aren't
supported. Missing or invalid text leaves the usual fallbacks in place.

Studio edits take priority for each field you check. In a curated gallery,
a photo's `caption` overrides Title and `description`
overrides Caption. An empty string suppresses that import. For screen readers,
authored alternative text, description and caption take priority, followed by
the embedded description, title and finally the readable filename.

### Show camera settings in the viewer

Set `SHOW_EXIF=true` in the site's environment and recreate the container.
Keep dropping photos into gallery folders as usual. The viewer shows the
camera model, lens model, focal length, aperture, shutter speed and ISO
when available. It skips missing or invalid fields. Local JPEG, PNG, still
WebP, still AVIF, HEIC/HEIF and JPEG XL originals within the inspection limits above are supported.

The default is off. This setting is independent of photo captions. When enabled,
review the model names in your exports before publishing. These are text
fields. The viewer does not display location, time or serial number tags.
**Showing or hiding EXIF does not change access to original files.**

## Changing the appearance

You can skip this step. Add photos as usual and Darkroom keeps the classic
dark theme, Inter and the original spacing and corners for each gallery.

### Preview changes offline

**Darkroom Studio** is an optional offline editor. It gives you an appearance
file and separate values to copy into Unraid. Use [Translations](#translate-your-portfolio-text)
for `content.json` and [Downloads](#offer-selective-downloads) for
`downloads.json`. Save both separately or [make a complete backup](#make-a-complete-backup).
You can also [save a Studio
bundle](#save-and-reopen-a-studio-bundle) to continue later on another computer
or [keep separate profiles](#keep-separate-profiles) for several sites.
Studio can't read or change a running site. Visitors never load Studio.

**Already have an appearance file?** Import your current `appearance.json`
before editing. The editor keeps your [watermark and protection settings](#watermarks-and-original-protection)
when you change other options. Check **Protect originals** before replacing
the file. Replacing or deleting it can make originals public. Keep
`PROTECT_ORIGINALS=true` (marked) or `PROTECT_ORIGINALS=unmarked` in the environment to keep protection on across
file changes. Environment settings take priority, including an explicit `false`.

1. On the project's GitHub page, choose **Code → Download ZIP**. Open your
   Downloads folder and extract the whole ZIP (on Windows, choose **Extract
   All**). Open the extracted folder and double-click **appearance.html**.
   Keep it beside the `customiser`, `assets` and `rust` folders. Studio
   runs in a browser with JavaScript enabled, without a server or a build.
2. In **Site**, enter a public name and slogan if you want to change them.
   A `name` or `slogan` in `content.json` overrides its Unraid value.
   In **Galleries**, keep your current settings, pick built-in folders or
   choose [automatic discovery](#automatic-galleries). Review everything in
   Photos before enabling discovery. A `categories` list in `content.json`
   takes priority. You can also [organise your galleries](#organise-galleries)
   independently of which ones you publish. After choosing photos, use
   [Browse portfolio](#browse-a-local-portfolio) to look through them.
3. In **Style**, choose a background and preview it on Desktop and Mobile.
   Studio saves the choice in your appearance file, bundles and profiles.
   You can also [import a LinkStack theme](#import-a-linkstack-theme),
   preview a portfolio template or pick a font pair and a theme.
   **Still waters** gives landscapes room, **Field notes** groups photos in
   rounded rows and **After hours** pairs warm colours with a tight urban grid.
   Choose **Apply template** to set typography, theme, spacing and corners.
   Leaving Style or editing those settings discards an unapplied preview.
   Only galleries included in your settings with **Site default** take the
   template layout. To include a folder you’re previewing, enter its ID
   under **Organise galleries** and choose **Add**. Switching templates
   updates those layouts until you choose one yourself. Imported layouts
   always count as your own. **Undo template** reverses the last application
   in this tab, keeping subsequent adjustments. Import and reset clear undo.

   Switch between Desktop and
   Mobile and scroll the sample gallery. Move a slider for a fixed size,
   or choose **Default** to leave that setting out. Try another name, photos
   or a logo in **Preview only**. The trial name appears only in Style.
   **Auto** estimates the colours
   from the sample cover or your selected photos. Your gallery order, the
   available WebP previews and how the browser resizes images can change the
   result. Only the choice of Auto goes into the file.
4. In **Protect**, choose **On · Unmarked copies** to protect
   originals without adding a mark. This hides the watermark preview and
   keeps any watermark settings for later. For a visible mark, choose
   **On · Watermarked copies** and preview the sample or your own PNG.
   Try a corner or the centre, then adjust size and opacity. The corner inset
   is 3% of the shorter side. Size fits the mark inside the chosen percentage
   of both dimensions. Opacity multiplies the PNG’s own opacity. Resizing and
   rounding can vary slightly between the browser and generated copies.
   Showing or hiding the preview affects only this tab.
5. In **Export**, review protection and choose **Download appearance.json**
   if you changed the appearance or organiser. Back up the current file.
   Copy the download to the folder mounted at `/config` (**Path 03: Config**).
   Keep the exact filename, even if the browser added a number. Copy any
   `logo.png` and your own `watermark.png` separately. Only watermarked
   protection requires a PNG at startup.
6. In Unraid, open **Docker → Darkroom → Edit**. Copy each value shown in
   Studio into the matching field for Name (`SITE_NAME`), Slogan (`SITE_SLOGAN`)
   or Galleries (`GALLERIES`). Blank details and unchanged gallery selection
   produce no value. To remove a slogan, clear it directly in Unraid.
   Check the [environment overrides](#set-up-the-file-by-hand) and click
   **Apply**. For file changes alone, restart Darkroom.

Studio keeps changes only in this tab. **Export before refreshing or closing.**
Use **Import** to reopen `appearance.json`, including gallery IDs,
cover filenames, photo orders, focal points and photo text. Unraid values are separate and stay unchanged on
appearance import. Preview images and the trial name are never exported. Studio
doesn't access browser storage, including settings saved by older versions.
A failed import leaves the previous settings in place. Fix the file and import
again before replacing it. **Reset** clears Unraid drafts and previews,
keeping protection and watermark settings if **Protect originals** is on.
Nothing is uploaded.

### Import a LinkStack theme

Download a supported ZIP from [LinkStack Themes](https://linkstack.org/themes/).
Leave it zipped. Open Studio in a current browser, import your existing
settings first, then choose **Style → Preview theme ZIP**. Review the colours
and the description of the local effect. **Apply theme** replaces only the
palette and background. Leaving Style cancels an unapplied preview.
**Undo theme** and **Undo template** each reverse the last use of that tool.
You can use them in either order. Undoing the earlier change first keeps the
newer palette visible. For example, apply Still waters, Galaxy and then Cloudy Storm.
Undoing the template and the last theme leaves Galaxy’s palette and background.
Manual choices made after applying a theme or template survive undo.
Opening another appearance file, switching profiles or resetting clears undo.

| Release and upstream licence | What Darkroom uses |
| --- | --- |
| [Galaxy 2.1](https://github.com/LinkStackOrg/galaxy) · GPLv3 | `--bgColor` for glass and the centre of the gradient, `--bgColor2` for the outer background and `--accentColor` for accents. Two layers of stars drift upwards. |
| [PolySleek 1.2](https://github.com/LinkStackOrg/PolySleek) · MIT | `--background-color`, `--menu-active-text-color`, `--button-background-color` and `--button-text-color` for background, accent, glass and text. Connected dots drift in two groups without pointer interaction. |
| [Cloudy Storm 1.4](https://github.com/LinkStackOrg/Cloudy-Storm) · MIT | A fixed palette based on the `#11111f` fog. Layered clouds, rain and gradual illumination replace Three.js and lightning. Reduced motion leaves a still cloudscape. |

The release readmes credit JulianPrieber and, for Galaxy and PolySleek, the
LinkStack team. Darkroom draws its own approximations with local CSS. It
keeps your fonts, navigation, viewer and layouts. It never installs the
upstream code, markup, fonts or artwork. No theme download or upload happens
inside Studio.

Studio checks **Theme Name** and **Theme Version** separately in one `readme.md`
(16 KiB maximum). For Galaxy and PolySleek it reads literal `#RGB` or
`#RRGGBB` edits in one simple `:root` block in `skeleton-auto.css`
(96 KiB maximum). For Cloudy Storm it checks for the stylesheet, body-end
template, fog image and Three.js filenames without opening those files.
Names identify compatibility only. Use a trusted download.

Use one folder or a flat ZIP with simple filenames, stored or deflated
entries and sizes in the local headers. Limits are 8 MiB zipped, 128 entries
and 16 MiB declared expanded size. Encrypted, streaming and multi-theme
archives are unsupported. Only the selected text is decoded in memory.

Export as usual and install only `appearance.json`. The same choices travel
in bundles and profiles. Keep **Theme** and **Background** on `inherit` in
Unraid, or override them independently. For example, `BACKGROUND=still`
keeps the palette. A custom theme has exactly four six-digit hex colours.
Studio and the site darken bright surfaces and lighten dim text and accents
for contrast while preserving the supplied values in the file.

```json
{
  "theme": { "background": "#090a0f", "glass": "#223344", "accent": "#ffffff", "text": "#ffffff" },
  "background": "galaxy"
}
```

### Browse a local portfolio

1. In **Galleries**, choose the parent **Photos** folder or drop it on the
   folder picker. You can also open a gallery in **Organise galleries** and
   choose individual photos. The quick preview shows up to three pictures.
2. Choose **Browse portfolio** above the quick preview. Open a cover or
   choose a gallery from the list. This includes every gallery with readable
   local photos, even private drafts. **Not selected** marks galleries
   outside your current built-in selection. Browsing never publishes files
   or changes the gallery being edited.
3. Compare **Desktop** and **Mobile**. Open any photo and use **Previous**,
   **Next** or the arrow keys. **Gallery** or Escape returns to that photo
   in the grid. Choose **All covers** to start again. **Exit preview** or
   Escape from a grid returns to Studio. Make edits and reopen to see them.

Studio uses the current branding, styling, cover crops, gallery and photo
order, and your photo text. Unranked files follow the local selection
order (filename order for a folder). With **Auto**, the covers grid stays
neutral and each gallery takes its colours from its own cover. The
individual photo view keeps that gallery’s colours. Studio estimates row breaks,
colour and visible watermarks. It can't see server settings, curated
content, embedded captions, smart layout choices or encoded copies.
It doesn't verify protection or which galleries are actually public.

Studio skips files the browser can't open. Use JPEG, PNG, WebP, AVIF,
HEIC, HEIF, JPEG XL or GIF supported by your browser. If HEIC, HEIF or JPEG XL preview fails,
you can still put supported stills in the site's photo folders and let
Darkroom convert them. If a file becomes unavailable, choose the
folder again. Photos load as you scroll and dense rows may use smaller
stills. Closing the preview releases its images. The organiser keeps
your local selection in this tab until you replace or clear it, switch
profiles, reload or close Studio. Browsing adds nothing to exports.

### Save and reopen a Studio bundle

1. In **Export**, review the public text and protection choice. Choose
   **Download Studio bundle** to keep `darkroom-studio.json` privately.
   It includes the public name, slogan and gallery selection shown for Unraid
   plus all appearance settings, including saved filenames, photo text,
   watermark settings and original protection. Blank site fields and **Keep
   current settings** still mean no change to those values on your site.
2. In Studio, choose **Import** and select the bundle. Confirm to replace
   all edits in this tab and clear local previews. Choose your photos again
   to preview them. Studio checks the complete file before replacing anything
   and asks separately before disabling protection or removing a visible mark.
   Version 1 bundles can be up to 18 KiB, including up to 16 KiB of compact
   appearance settings.
3. To install, follow **Export**. Back up your existing settings, download
   `appearance.json` to Config and copy the displayed values to the matching
   container settings. Keep the bundle outside Config. Check gallery discovery,
   environment overrides and protection before applying or restarting.

Supply your Photos folder, `logo.png`, any required `watermark.png`,
`content.json`, `downloads.json` and other container settings separately.
The bundle contains no image files, folder paths, mail settings or credentials. Enter only public
text in Studio. Anyone with the bundle can read it.

### Keep separate profiles

1. Set up one site or import its Studio bundle. In **Site → Profiles for
   multiple sites**, give it a private name and choose **Save profile**.
   This saves a copy in the current tab. Save again after edits. A new
   name saves another copy of the open site. This ordinary save excludes
   `content.json` and `downloads.json`, even when the drafts are open.
2. To set up a different site, choose **Start blank** before entering its
   details or importing its `appearance.json`. A blank site starts with
   protection off. **Reset** keeps active protection and watermark settings,
   so use it only for the same site.
3. Pick a saved name and choose **Switch to saved profile**. Confirm to
   discard unsaved edits and clear local previews. Choose images again if
   needed. **Export** uses the open draft only. Check the site name, galleries
   and protection before installing its files.
4. Choose **Back up all profiles · settings only** for a version 1 backup. Keep
   `darkroom-profiles.json` private and outside Config. It contains every
   saved name and [Studio bundle](#save-and-reopen-a-studio-bundle),
   including filenames and captions. It excludes unsaved edits, images and
   both private files. Use a complete backup below to keep those files.
   Check that the download finished before choosing **I saved the backup**
   to dismiss the close reminder. Saving a profile again restores the reminder.
   Browsers can skip close warnings, so always check your files.
5. On any computer, open Studio and **Import** the backup. Studio validates
   the whole file. Review the list, then choose **Restore profiles**. A
   matching name replaces the entire profile, including any saved private
   files. A version 1 backup always removes those copies. Other profiles
   and the open draft stay unchanged. Switch to the profile you want to edit.

Version 1 backups can hold up to 50 profiles in 1 MiB. Names are case
sensitive. Profiles disappear when the tab closes or reloads.

### Make a complete backup

1. In **Site → Profiles for multiple sites**, switch to the site you want
   or start blank for a new one. Set up its public name, slogan, gallery
   selection and appearance. Open that same site’s `content.json` in
   **Translations** and `downloads.json` in **Downloads** if you use them.
   Studio cannot tell which installation a file came from.
2. Give a new site a unique profile name. Choose **Save with private files**
   and check the name and files before confirming. This saves the whole
   open content file, including translations, contact details and curated
   galleries, and the open download rules. Missing files stay absent. An
   empty file such as `[]` for downloads is a real choice and stays empty.
   Save again after edits. Repeat for each site. Keep private files with
   their own profile by switching sites before opening the next files.
3. Choose **Review complete backup**. Check the included files for every
   saved profile, then **Download complete backup**. Verify
   `darkroom-backup.json` before closing the tab. Unsaved changes stay out.
   This is readable JSON. Keep it private, outside Config and Photos.
   Version 2 accepts up to 50 profiles in 8 MiB total, with up to 16 KiB
   of appearance settings, 1 MiB of content and 64 KiB of download rules
   per profile. Studio checks compact UTF-8 sizes and rejects the whole
   import if a file is invalid or the combined list would exceed the limits.
4. In a fresh Studio tab, choose **Import**, review additions, replacements,
   protection and file omissions, then choose **Restore profiles**.
   **Cancel** or Escape leaves everything unchanged. If you replace the
   profile you were editing, the open draft stays separate until you switch.
5. **Switch to saved profile** for one site at a time. Follow **Export**
   to download `appearance.json` and copy the displayed container values.
   Download each included `content.json` and `downloads.json` in its own
   editor. Check the protection and original download choices. Keep the
   files for each site in separate folders. Back up Config before installing
   those individual files. Never install the backup itself.

Keep photo originals, preview images, branding, watermarks, folder text
and other container settings separately. Set credentials in the environment.
Never put secrets in free text or links. Use image paths in content files.
Studio rejects embedded data URLs and URL credentials in image references
and links. Server overrides and the preview-only download controls are
outside the backup.

### Organise galleries

Open **appearance.html** and import your current `appearance.json` if you have one.
In **Galleries**, drop the parent **Photos** folder onto the folder picker
or press **Choose Photos folder**. For example, choose `Photos` for
`Photos/Wildlife/fox.jpg`. A browser may ask to upload the folder. Studio
reads it locally and sends nothing. This leaves publication settings alone.

Studio uses [automatic gallery IDs](#automatic-galleries) and filename order.
It skips reserved and hidden folders, deeper files and photos the browser
can’t open. Browser support and server checks can differ. For custom IDs,
unverified names or browsers without folder support, use the manual steps
below. Above 2,500 candidate photos, choose a smaller local set or work
manually. Empty or oversized selections leave your previews in place.

1. In **Organise galleries**, pick a gallery or add one manually. On your
   site's **Site map** (`/sitemap`), copy its link. Paste it into the editor
   or type an ID such as `film`. Choose **Open for text** to edit photo text
   without changing gallery order. **Add** or Enter in the field saves the
   gallery to your list, including any custom order. Studio keeps only the
   ID and never visits the link.
2. Folder previews alone add nothing to `appearance.json`. Changing a layout,
   cover, focal point or photo order includes the gallery in the saved list.
   **Move up** or **Move down** turns on **Show
   these galleries first**. Moving or checking the box saves the whole list.
   Remove unwanted entries first. The first available gallery becomes
   your home page by default. In covers mode
   with multiple galleries, it becomes the first card. All others, including
   new folders, follow in their usual order. Leave the box off to keep the
   order from your site. **Remove** clears just that gallery’s settings and previews.
3. Choose a **Layout** and compare **Desktop** and **Mobile**. **Site default**
   keeps the existing layout. The quick preview uses sample titles and up to
   three photos. Your published titles, curated layouts, captions, file
   flags and the rest of the gallery can change how rows fit.
4. Use the folder previews or **Choose photos** to replace this gallery’s
   selection with individual files. Keep the exact filenames, including
   capitals. To pick a cover, select its
   thumbnail. **Use default cover** clears that choice.
5. To put some photos first, choose just those files. Drag a row onto
   another position, tap the arrows or focus an arrow and press Enter or
   Space. Moving a photo saves the entire list in the editor. **Use this
   order** saves it without moving anything. The quick preview shows the first
   three selected photos in that order. The site puts all remaining photos,
   including new arrivals, after them in their [usual order](#photo-order).
   You can arrange photos with **Show these galleries first** turned off.
6. Thumbnails stay available across gallery switches in this tab. Choosing
   another Photos folder replaces the previews and keeps your edits.
   Importing settings, restoring samples or refreshing clears the previews.
   Previously ordered filenames stay on the list even if you choose only
   some of them. **Clear order** restores the
   site's usual order and keeps your cover. To start a shorter list, clear
   the order and choose a new selection.
7. Choose **Focal point** under a photo. Click or tap the subject in the
   full image, or move the horizontal and vertical sliders with the arrow
   keys. Check the 3:2 crop and choose **Apply**. This affects gallery
   covers on the home page and site map and [mobile panorama previews](#mobile-panorama-previews).
   The viewer, zoom and loading preview keep the full composition.
   **Reset to centre** followed by **Apply** clears just that point.
   Saved points survive **Clear order** and can be reset without local files.
8. Check **Protect originals**, download `appearance.json`, copy it to
   your config folder and restart Darkroom. Leave `content.json` and your
   Unraid settings in place. Check each gallery and the covers on your site map.

Only published galleries and their existing photos can match. Photo orders
and focal points skip missing names, ambiguous filenames and repeated uses of the same file.
Those repeated photos keep their relative order and share links. If the chosen
photo is missing or two different photos in a curated gallery share its
filename, Darkroom tries `cover.jpg`, then the automatic cover. This never moves,
renames or uploads photos. The organiser does not control access to files.
Keep private files outside the photos folder.

### Edit photo text

1. In Studio, **Import** your current `appearance.json` first. In **Galleries**,
   choose your Photos folder. For individual files, enter the gallery link or
   ID in **Organise galleries**, choose **Open for text**, then **Choose photos**.
   Check the ID against your site map, especially for curated galleries.
2. Choose **Edit text** under a thumbnail. **Title** appears under the photo.
   **Description** and **Copyright** appear in the viewer. Enter the credit
   you want visitors to see, such as “2026 River Studio”. **Alt text for
   screen readers** describes what the picture shows. Copyright is never
   used as alt text. All these fields are public even with original protection
   on. Titles, descriptions and alt text can also appear in link previews.
3. Typing checks a field. Check an empty field to clear it, including any
   matching text in `content.json` or enabled JPEG captions. Clearing alt
   text restores the usual [screen reader fallback](#use-titles-and-captions-from-lightroom).
   Uncheck a field to remove its Studio override and use the site’s own
   text again. The quick preview includes the credit beneath the photo.
   In **Browse portfolio**, open the photo to see it in the viewer. Studio
   shows your edits only. It never changes your photos, imports embedded
   text or turns on `SHOW_PHOTO_CAPTIONS`. Only a copyright credit you enter
   in `photoText` appears in the viewer. Darkroom does not take it from
   EXIF, Lightroom or extra keys in `content.json`.
4. Choose **Apply text**. In **Export**, review public photo text and
   protection, then download `appearance.json` (16 KiB total). Back up the
   existing file, copy the download to `/config/appearance.json` and restart
   Darkroom. Update Studio and Darkroom together before using `copyright`.
   Older versions reject unknown settings. Reopen the download with **Import** to edit saved text
   by filename or select your photos again for thumbnails.

Edits follow the exact gallery ID and filename, including capitals, even
if you replace the image. Remove old text before reusing a filename.
Darkroom skips missing or ambiguous matches within each gallery. The same
filename in another gallery has its own text. Text edits alone leave
discovery, order and links intact. No curated gallery list is needed.

#### Edit several photos in one gallery

1. Choose **Edit multiple photos**. Tick the filenames you want or choose
   **Select all**. The list includes saved text and ordered filenames even
   when their thumbnails are missing. With the keyboard, use Tab to move
   between controls and Space to toggle a checkbox.
2. For each shared title, description or copyright, choose **Keep** to
   preserve each photo’s current value, **Replace** to enter shared text,
   **Clear** to suppress that field or **Use site text** to remove the
   Studio override. For copyright, removing the override removes the credit.
3. Set alt text separately beside each selected filename. Describe what
   distinguishes the photo. Without its own alt text, a photo may inherit
   the same description or title as the rest of the group.
4. Choose **Review changes** to compare old and new values by filename.
   **Back to editing** keeps your selections. **Cancel** or Escape discards
   the batch. **Apply changes** updates the open draft in one step. Each
   copy of shared text counts towards the 16 KiB limit. If the edits do
   not fit, shorten the text or select fewer photos.
5. Save changes to your profile if you use one. A Studio bundle or profile
   backup includes saved photo text and filenames, so keep it private.
   Export and install `appearance.json` as above to publish the edits.

### Set up the file by hand

1. Copy [appearance.example.json](appearance.example.json) into your site's
   config folder and rename it `appearance.json`. In Docker this is
   `/config/appearance.json`. Keep it separate from `content.json`.
2. Keep just the settings you want. For example, `{"theme":"forest","cornerRadius":0}`
   gives you green accents and square corners. Use double quotes around words
   and whole numbers without units for sizes. Omit the comma after the last setting.
3. Optionally put a `logo.png` in the same folder. It appears above your name.
   Use a PNG you are happy to publish, including its metadata. Darkroom serves
   those bytes unchanged. A small transparent square works well.
4. Restart Darkroom after changing the file or logo. If you protect originals,
   keep that setting when resetting other appearance choices.

| File setting | Environment override | Default | What you can choose |
|---|---|---|---|
| `typography` | `TYPOGRAPHY` | `modern` | Any [font pair below](#choosing-fonts) |
| `theme` | `THEME` | `classic` | Classic dark, automatic colour from each gallery cover (`auto`), fixed blue (`ocean`), green (`forest`) or warm (`ember`) accents, or a [custom palette](#import-a-linkstack-theme) in JSON only |
| `background` | `BACKGROUND` | `ambient` | Ambient glow (`ambient`), a still wash (`still`), aurora (`aurora`), drifting lights (`starfield`), gentle rain (`rain`), or [theme effects](#import-a-linkstack-theme) (`galaxy`, `polysleek`, `cloudy-storm`) |
| `cornerRadius` | `CORNER_RADIUS` | 10–18 by layout, 8 in the viewer | 0–32 pixels, with 0 for square. The viewer caps rounding at 8 pixels. Film, zoomed photos and fullscreen slideshows stay square |
| `gallerySpacing` | `GALLERY_SPACING` | Varies by layout | 4–32 pixels between tiles. Isolated photos keep extra breathing room |
| `nameSize` | `NAME_SIZE` | Responsive | 16–36 pixels for your name in the header |
| `logoSize` | `LOGO_SIZE` | 48 | 24–80 pixels for the logo box. The image keeps its proportions |
| `watermarkPosition` | `WATERMARK_POSITION` | `bottom-right` | `top-left`, `top-right`, `bottom-left`, `bottom-right` or `center` |
| `watermarkSize` | `WATERMARK_SIZE` | 20 | 5–50 percent of the photo’s width and height, keeping the mark’s proportions |
| `watermarkOpacity` | `WATERMARK_OPACITY` | 65 | 1–100 percent of the PNG’s own opacity |
| `protectOriginals` | `PROTECT_ORIGINALS` | `false` | `false` for public originals, `true` for marked copies only, `"unmarked"` for copies without a mark |
| `galleries` | — | `[]` | One entry per gallery ID, e.g. `[{"id":"film","layout":"urban","cover":"Dawn.jpg","photoOrder":["Sunset.jpg","Dawn.jpg"]}]`. Only `id` is required. Use each filename once in `photoOrder`, without a folder path. |
| `useGalleryOrder` | — | `false` | `true` puts published galleries in the order listed above, followed by the rest |
| `photoText` | — | `[]` | One entry per gallery and filename, e.g. `[{"gallery":"film","file":"Dawn.jpg","caption":"First light","alt":"Sunrise over the harbour","copyright":"2026 River Studio"}]`. Include at least one of `caption` (title), `description`, `alt` or `copyright`. [How overrides work](#edit-photo-text) |

Inside a gallery entry, add `"focalPoints":{"Dawn.jpg":[80,25]}` to keep
the point 80% from the left and 25% from the top in view. Use exact
filenames without folder paths and two whole numbers from 0 to 100.
The default is `[50,50]`. Only the dimension that gets cropped will shift.

Darkroom reduces large names and logos on narrow screens. Each appearance
environment setting overrides the matching file setting unless blank or set to
lowercase `inherit`. Use `inherit` only in the environment. In JSON, omit the
field to use the built-in default. The process environment
takes precedence over a local `.env`. Remove the sample `TYPOGRAPHY: gallery`
from Compose or select `inherit` for **Typography** in Unraid to let the file choose your fonts.
Invalid theme, background or size overrides in the environment give a warning and are ignored.
An unknown environment font preset selects Modern.

Leave **Background** on `inherit` in Unraid to use the file or the original
ambient glow. To turn off motion for everyone, choose `still` or put
`{"background":"still"}` in your appearance file. Restart after a change.
All effects use local CSS. Visitors can check **Pause background motion**
below the header for the current page, even without JavaScript. The same
control in Studio pauses only the preview. Every background stays still
when the device requests reduced motion. The viewer and exhibition hide
the background and its control.

To match each gallery to its photos, put `{"theme":"auto"}` in `appearance.json`
or set `THEME=auto`, then restart. Darkroom uses the same cover you see on the
site map to tint the background, glass panels and accents. When the cover
changes, reload the page after Darkroom finishes preparing the preview.
The photos stay unchanged and the full-screen viewer stays neutral.

Other pages and empty galleries use neutral dark colours. You’ll also see
these while the cover’s small WebP preview is missing or if its colours
average to grey. A small original that needs no resized copy or a GIF
may have no preview. You can always choose a fixed theme instead.

Use a regular JSON file up to 16 KiB. Darkroom checks the whole file on startup,
including overridden fields. Unknown or repeated keys, invalid values and
unreadable files stop startup. Check the logs or run `/darkroom check` with
the same mounts and environment. An invalid logo gives a warning and the site
opens without it. PNG limits are 4 MiB on disk, 4096 pixels per side and
16 MiB of decoded frame data. Use regular files for both, as symlinks are rejected.

### Watermarks and original protection

**To protect originals without a visible watermark**, set
`PROTECT_ORIGINALS=unmarked` before publishing and recreate the container.
Or put `{"protectOriginals":"unmarked"}` in `appearance.json` and restart
Darkroom. Leave out `watermark.png` if you like. If one is installed,
Darkroom still validates it but omits it from every photo, including zoom.

**To add a visible watermark**, follow these steps.

1. Save your signature or logo as a still PNG with a transparent background.
   Crop away excess space and choose a colour that shows up on your photos.
   Put it in the config folder as `watermark.png` (in Docker, `/config/watermark.png`).
   The same PNG limits as for the logo apply.
2. Restart Darkroom. It adds the mark near the bottom right of generated
   WebP, AVIF and optional JPEG XL copies, including copies of small photos. Your files stay
   untouched. **A watermark alone leaves originals public.** Visitors can
   still download unmarked originals. JPEG, PNG, WebP and GIF photos may also show
   the original during processing, on failure and when zooming.
3. To keep originals off public photo routes, set `PROTECT_ORIGINALS=true`
   in the container environment before publishing and recreate the container.
   Or put `{"protectOriginals":true}` in `appearance.json` and restart.
   Keep the setting in place. Removing or overwriting the file can turn
   protection off unless you set it in the environment.

To move the mark or change its size or strength, edit the same file and restart.
For example, this puts a slightly larger, fainter mark in the middle.

```json
{
  "protectOriginals": true,
  "watermarkPosition": "center",
  "watermarkSize": 30,
  "watermarkOpacity": 50
}
```

In the file, use JSON booleans for `true` and `false` and a quoted string for
`"unmarked"`. An invalid setting, a missing PNG with `true`, or a broken or
fully transparent PNG in any mode stops startup. With `inherit` or a blank
environment setting, a missing file or omitted protection setting defaults
to public originals. Set the mode in the environment to keep it across edits.

**Both protection modes** wait for a re-encoded WebP before showing a photo.
Refresh the page after processing. Galleries, About portraits, direct links,
social previews and the site map use display copies stripped of embedded metadata.
Even zoom and `?original` return only a display copy (up to 3840 pixels on the
long side, never enlarged) or a 404. Smaller photos can retain their full dimensions.
GIF inputs, oversized files and photos that fail processing stay
unavailable. Export them as smaller sRGB JPEG, PNG or WebP files.

Keep the cache private and let only this site write to it. Never serve the
photos folder separately. If you change protection mode or replace a mark,
purge older copies from any proxy or CDN you use. Darkroom rebuilds its own
copies but cannot recall previous downloads, browser caches or shared previews.
Visitors can still save or capture displayed photos. Filenames, captions and
any enabled camera details remain public.

## Choosing fonts

To try Gallery, set `"typography": "gallery"` in the appearance file or add `-e TYPOGRAPHY=gallery`
alongside `-e SITE_NAME=...` in the Docker command and recreate the container.
In Compose, add `TYPOGRAPHY: gallery` under your site's `environment` and run
`docker compose up -d`. In Unraid, select `gallery` in **Typography** and apply the change.
For a local run, put `TYPOGRAPHY=gallery` in `.env` and restart Darkroom.

| Preset | Your name and headings | Navigation, text, captions and forms |
|---|---|---|
| `modern` (default) | Inter | Inter |
| `editorial` | Playfair Display | Source Sans 3 |
| `gallery` | Cormorant Garamond | Inter |
| `scandinavian` | Manrope | Manrope |
| `cinematic` | Bodoni Moda | DM Sans |
| `documentary` | Libre Baskerville | Source Sans 3 |
| `analog` | Space Grotesk | IBM Plex Mono |
| `natural` | Lora | Nunito Sans |

Capitalisation and surrounding spaces don't matter. Darkroom serves just the
selected fonts from your site. They cover Latin text. The browser uses local
fallback fonts for missing characters.

## Settings

| Variable | Default | What it does |
|---|---|---|
| `SITE_NAME` | `[Your Name]` | Header, About panel, page title, email sender name |
| `PUBLIC_URL` | *(empty)* | Public site address for absolute links and the XML sitemap |
| `SITE_SLOGAN` | *(empty)* | Line under the name; hidden when empty |
| `TYPOGRAPHY`, `THEME`, `BACKGROUND`, `CORNER_RADIUS`, `GALLERY_SPACING`, `NAME_SIZE`, `LOGO_SIZE` | [Appearance defaults](#changing-the-appearance) | Override individual appearance settings |
| `ABOUT_BIO` | placeholder text | Biography in the About panel |
| `ABOUT_CITY`, `ABOUT_COUNTRY` | *(empty)* | Shown as "City, Country" |
| `ABOUT_LOCATION` | *(empty)* | Free-text location; replaces city + country |
| `ABOUT_PHOTO` | first image in `about/` | Profile photo, as a path inside `/photos` |
| `SOCIAL_INSTAGRAM`, `SOCIAL_X`, `SOCIAL_FACEBOOK`, `SOCIAL_LINKEDIN`, `SOCIAL_BEHANCE`, `SOCIAL_FLICKR`, `SOCIAL_YOUTUBE`, `SOCIAL_500PX`, `SOCIAL_LINKTREE` | *(empty)* | Full `https://` URLs; each one set adds an icon. `SOCIAL_LINKTREE` takes any link-in-bio page (Linktree, Beacons, Carrd…) |
| `SOCIAL_EMAIL` | *(empty)* | An address shown as an email icon |
| `GALLERIES` | `featured,fauna,people,landscape,urban,film` | Built-in galleries in order, or `auto` alone for [automatic galleries](#automatic-galleries) |
| `HOME_PAGE` | `gallery` | Open the first gallery or choose `covers` for a [grid of gallery covers](#choose-the-home-page) |
| `MULTILINGUAL` | `false` | [Offer a language choice](#offer-a-language-choice) for navigation and common controls |
| `DOWNLOADS` | `false` | Only `true` enables [selective downloads](#offer-selective-downloads) from `downloads.json` |
| `SMART_LAYOUTS` | `false` | Set to `true` for [smart layouts](#smart-layouts) based on each folder’s photos |
| `PHOTO_ORDER` | `filename` | [Photo order](#photo-order) inside each gallery. Choose `filename`, `newest`, `oldest` or `date-taken` |
| `GALLERY_<ID>_TITLE` | per gallery | Rename a built-in gallery, e.g. `GALLERY_FAUNA_TITLE=Wildlife` |
| `GALLERY_<ID>_TAGLINE` | per gallery | The quote under a built-in gallery's title |
| `SHOW_PLACEHOLDERS` | `true` | For fixed lists, `false` hides empty galleries unless all are empty |
| `MARK_PLACEHOLDERS` | `true` | Small "Placeholder" tag on stand-in photos |
| `SHOW_EXIF` | `false` | Only the exact value `true` shows camera settings in the viewer |
| `SHOW_PHOTO_CAPTIONS` | `false` | Only the exact value `true` publishes [embedded JPEG titles and descriptions](#use-titles-and-captions-from-lightroom) |
| `SHOW_GALLERY_INTROS` | `false` | Only the exact value `true` publishes [gallery introductions](#add-a-gallery-introduction) from `description.txt` |
| `MOBILE_PANORAMA` | `false` | Set to `true` for taller [mobile panorama previews](#mobile-panorama-previews) |
| `CONTACT_TO` | *(empty)* | Where contact-form messages go |
| `GMAIL_USER`, `GMAIL_APP_PASSWORD` | *(empty)* | The Gmail account that sends them (see below) |
| `SMTP_HOST`, `SMTP_PORT`, `SMTP_SECURE` | `smtp.gmail.com`, `465`, `true` | Use another mail server instead of Gmail. Darkroom rejects non-integer or out-of-range ports at startup |
| `TRUST_PROXY` | `false` | Enable only behind a trusted proxy that replaces visitor-supplied forwarding headers (see below) |
| `PORT` | `8080` | Port inside the container |
| `PHOTOS_DIR`, `CONFIG_DIR`, `CACHE_DIR` | `/photos`, `/config`, `/app/.cache` in Docker | Photo library, optional overrides and writable cache |
| `HSTS_ENABLED` | `false` | Sends `Strict-Transport-Security` for one year. Enable only on HTTPS-only sites |
| `EARLY_HINTS` | `false` | May send a font-only 103 on the first HTML response of a fresh HTTP/1.1 connection |
| `TRUST_PROXY_HOPS` | `1` | Entries to skip from the right of `X-Forwarded-For`. Integers clamp to 1–32, invalid input falls back to 1 |
| `TRUSTED_PROXIES` | loopback, RFC 1918, `fc00::/7` | Comma-separated CIDRs for the immediate proxy. An empty or invalid list trusts no peers |
| `RESOURCE_PROFILE` | `balanced` | Background encoding workers. `balanced` (2), `low-power` (1), `performance` (4). Unknown profiles use 2 |
| `ENCODE_CONCURRENCY` | `profile` | Blank or `profile` uses `RESOURCE_PROFILE`. Integers override it and clamp to 1–8. Invalid input uses 2 |
| `JXL_OUTPUT` | `false` | Only `true` adds lossless JPEG XL display copies for compatible browsers. Keeps WebP and AVIF |
| `PUID`, `PGID` | *(unset)* | User and group for privilege dropping on a root start only (defaults to 99:100) |

Use exactly `true` to enable `HSTS_ENABLED`, `EARLY_HINTS` or `TRUST_PROXY`.
On Unix the inherited `LC_ALL`, `LC_MESSAGES` or `LANG` (first present) determines
filename collation. Locale aliases and Unicode ordering can vary across ICU versions.

## Contact form

The form needs `CONTACT_TO`, `GMAIL_USER` and `GMAIL_APP_PASSWORD`. Until all
three are set, it tells visitors messages can't be sent right now, and the log says why.

Use an app password for `GMAIL_APP_PASSWORD`. On the sending Google account, turn on
2-Step Verification, then create one under Google Account → Security → App passwords. Messages
go to your inbox. Replying answers the visitor directly. Each visitor can send at most 5
messages per 15 minutes. Keep implicit TLS enabled. Use `SMTP_SECURE=false` only with an
isolated test server because it sends credentials and messages over plain TCP.

Darkroom accepts a native form at `/contact`. A successful submission redirects
to `/thanks`. With `MULTILINGUAL=true`, the server shows validation errors in
the selected language instead of browser prompts. It keeps the draft and
available photos on the form. Only the language travels to the thank-you
page, for example `/thanks?lang=it`.

JSON clients can still post `name`, `email` and `message` to `/api/contact`.
API errors stay in English. Both paths share a sliding limit per IP address
across all languages. Valid attempts count even if delivery fails or the limit is reached.
At 4,096 active addresses, new addresses must wait until a slot expires.

## Upgrading from Node

1. Save the old image reference, environment, mounts and any `content.js`. Keep the
   original config and cache available for rollback. Try one site with a new dedicated
   cache first. Check permissions, remove shell-based healthchecks and review proxy
   trust. Existing environment-only sites need no content file.
2. Pull `ghcr.io/tobechukwu-njoku/darkroom:latest`. Convert custom content as described
   below. Test your mounts and settings with
   `docker run --rm` using the same flags as your site and `check` after the image name.
   This validates configuration without starting the server. Inspect the logs and
   verify the actual photos after starting it.
3. Recreate the container. Check health, the first gallery, viewer, About and Contact before switching other sites.
   Update links and proxy rules to allow the new page paths.

### Converting content.js to content.json

Darkroom warns about a mounted `/config/content.js` and ignores it. It no longer serves
`/content.js`, `/app.js` or `/style.css`. For a legacy `window.PORTFOLIO = {...};` file,
copy just the object to `/config/content.json`. Use strict JSON with double-quoted
keys and strings. Remove comments, trailing commas and executable expressions.

Each supplied **top-level** field replaces the generated field. Omit fields to keep
their environment defaults. For example, `{"name":"Ada"}` changes only the name.
Supplying `categories` replaces the entire gallery list. To show just one curated
gallery in the given order, put a photo at `/photos/urban/tower.jpg` and use

```json
{
  "autoScanFolders": false,
  "categories": [{
    "id": "urban", "title": "City", "layout": "urban",
    "photos": [{
      "src": "images/urban/tower.jpg", "w": 3, "h": 4,
      "alt": "Clock tower", "caption": "Big Ben, 2024", "isolate": true
    }]
  }]
}
```

Set an optional `description` on a gallery or photo for search engines. Your
photo's `alt` takes priority for screen readers. When blank, Darkroom uses the
photo description, then the caption, then [optional embedded text](#use-titles-and-captions-from-lightroom)
before falling back to the filename.

Use local paths under `images/` and positive dimensions. With `autoScanFolders` enabled,
additional photos in each gallery folder are appended. Malformed JSON or an invalid
model stops startup. Keep mail credentials in the environment. A square `favicon.png`
in `/config` replaces the built-in icon.

### Links and viewer controls

Replace `/#fauna` with `/fauna` and `/#about` with `/about`. Browsers never send
fragments to the server, so old hash links open the configured home page.
Both `/` and `/index.html` serve it. Each enabled gallery has its own path, as do
`/contact`, `/thanks` and `/sitemap`. Image links under `/images/` still accept
`?w=` but use available sizes or, without protection, the original.

Choose **Share** to open your device’s share menu. If sharing is unavailable,
Darkroom copies the link and briefly shows **Link copied**, or offers the
address for you to copy manually. Cancelling the share menu leaves your
clipboard alone.

You can also right-click or long-press **Share** and copy the link, even
without JavaScript. After a swipe or arrow scroll the address bar can still
show the previous photo. **Share** points to the visible photo in its named
gallery, even from the home page.
Use Previous, Next and Close, or tap the empty space around the photo to close.
Use Left and Right, swipe the photo or scroll horizontally to move between photos.
Without JavaScript these gestures depend on browser support. Previous and Next
always wrap at the ends. Escape does not close the viewer.

With JavaScript enabled, Previous, Next, thumbnail selections and slideshow
advances briefly crossfade between photos when both views have pixels ready.
The viewer reuses the displayed image without another download. Swipes keep
their natural scrolling where the browser supports it. Elsewhere they move
like Previous and Next. Turning on reduced motion stops the fade.

With JavaScript enabled, the viewer can show a temporary preview while the
larger photo loads. It uses the matching gallery tile already in the browser,
including any watermark and the full width of a cropped panorama. The preview
adds no download and disappears when you leave the photo or loading fails.
With reduced motion enabled, the larger photo replaces it without a fade.

If a photo or a sharper zoom copy takes more than 300 milliseconds to load,
a small message appears over the photo. Screen readers can announce it in
the selected language. The message leaves the preview and controls in place,
stays behind the language menu and clears when loading finishes, fails or
is no longer needed. This works automatically with JavaScript enabled and
adds no image requests.

With JavaScript enabled, controls and captions fade after four seconds of
inactivity. Tap the photo, move the pointer or use the keyboard to bring
them back. Controls stay visible while you tab through them. With reduced
motion enabled they disappear without fading. Without JavaScript they
stay visible.

### Browse nearby photos

With JavaScript enabled, opening a photo in a gallery of two or more
shows up to seven thumbnails below the controls. This also works with
shared links and **Resume photo**. The white border marks the current
photo. A small heart marks photos saved to your favourites in this browser.
Swipe along the strip on a narrow screen and tap anywhere on a thumbnail,
including the heart, to jump to that photo.

Thumbnail previews grow when the screen has room in both directions.
On phones and short windows the strip stays compact to leave room for
the main photo. Each preview fits the whole image, including corner
watermarks.

Choose **Hide thumbnails** to collapse the strip. It stays hidden as you
browse, even if you close and reopen the viewer on the same page. Choose
**Show thumbnails** to bring it back. Reloading the page resets this choice.

Tab to the thumbnails, then use Left and Right to move between them and
Enter to open one. Escape returns focus to the button and hides the strip.
Press Enter or Space on **Show thumbnails** to focus the current thumbnail.

Choose **Show all photos** beside the strip to open a scrollable grid of
the whole gallery. It opens on the current photo and pauses any slideshow.
Scroll and tap a photo, or use the arrow keys and press Enter. Home and
End jump to the first and last photos. **Back to photo** or Escape closes
the grid and returns focus to **Show all photos**.

The strip and grid reuse photos already in the browser or load small
published copies with the same watermark settings. The grid loads previews
as they come into view. A number keeps the link usable when no preview
is available.

### Play a slideshow

Open a photo in a gallery with at least two pictures and choose **Play
slideshow** beside the magnifier. No setup is needed. Playback always starts
with the photo on screen, fits it to the viewer, then advances every seven
seconds. After the last photo it goes back to the first. Opening a gallery
or following a photo link never starts playback.

Move the pointer to reveal the controls. Choose **Pause slideshow**, tap the
photo, swipe, zoom or switch tabs to pause. To use the keyboard, Tab to Play
and press Space or Enter. Press it again to pause. Slide changes are instant.
With reduced motion enabled, controls disappear without fading.

If your browser offers **Enter fullscreen**, you can choose it before
pressing Play. Choose **Exit fullscreen** to return to the window. Playback
also works in the usual viewer. Both features need JavaScript.

### Run an exhibition on a TV or gallery display

Open the first photo you want to show and choose **Exhibition**. In a
gallery with at least two photos, this starts the seven-second loop and
asks the browser for fullscreen. If fullscreen is unavailable or refused,
the show continues in the window. It needs JavaScript and never starts
automatically.

Each photo fits the display against black, with the same protection and
watermark as the viewer. Captions and thumbnails stay hidden. The cursor
and controls disappear when idle. Move the pointer to show the controls.
Exhibition uses the same brief crossfade and reduced motion setting as the viewer.

Choose **Pause**, tap the photo or press Space to pause. Choose **Resume**
or press Space again to continue. Switching tabs pauses the show too.
Choose **Exit exhibition** or press Escape to return to the current photo
with playback stopped. An open thumbnail strip returns. If you entered
fullscreen before starting, use **Exit exhibition** to keep it.

### Zoom and photo enquiries

With JavaScript enabled, use the magnifier by the photo number or double-click
or double-tap a point on the photo to zoom to 2×. Pinch or use the mouse wheel
over the photo for finer control, up to 6×. Drag to pan. Use `+` and `-` to
zoom, the arrow keys to pan and `0` to fit. The magnifier and double-tap or
double-click also reset the view. Changing photos, closing or resizing resets
zoom. Browser zoom shortcuts and pinch outside the photo remain available.

Zoom needs no setup. It enlarges the current picture immediately. Once you
pause, it can request the original if the selected image has too few pixels
for the enlarged view. AVIF, HEIC, HEIF and JPEG XL photos and protected originals use a WebP
display copy for this step. It keeps the current picture until the
higher-resolution image decodes. On touch devices or screens up to 768 CSS pixels wide,
that extra request is limited to 12 megapixels and 8 MiB. Elsewhere the limits
are 24 megapixels and 16 MiB. Either way, neither side can exceed 8192 pixels.
Above these limits or if loading fails, you can still zoom the current picture.
These limits apply only to extra zoom requests. Normal responsive image
selection can use an unprotected JPEG, PNG, WebP or GIF original before encoding completes.

Choose **Enquire** beside **Share** to ask about the photo on screen.
Contact shows a thumbnail and a link back to that photo. If you need to
correct a field, the photo stays with your draft. If the photo is no longer
available when you send, Darkroom keeps the draft and lets you choose
**Send without photo**. It won’t send the enquiry about a replacement.

Photo enquiries use the same mail settings and limits as ordinary messages.
There are no IDs to set up. Look for **Photo enquiry from** at the start of
the email subject. Only a verified enquiry gets that prefix. For both single
photos and favourites, the verified links and file paths appear above the
first `--- Visitor message ---` line. The visitor’s text starts below it.
Set `PUBLIC_URL` to your site’s address to get a full link that opens the exact
photo, such as `https://photos.example/urban#photo-…`. If the address is missing
or invalid, the email gives a relative path such as `/urban#photo-…`. Append
that path to your site’s address to open the photo. The JSON API is unchanged.

You can add photos, renumber files in the same gallery (for example, rename
`01-heron.jpg` to `03-heron.jpg`) and rebuild the image cache without changing
the `#photo-…` link. No setup is needed. Darkroom reads each original at startup
and when it changes, using its contents and filesystem identity to tell photos
apart. Editing a file changes its link. Replacing it, restoring a backup or
moving to different storage can also change the link. Keep the gallery URL
the same. Repeated uses of one file are numbered in order of appearance.

If you remove a photo, its `/photo/…` share link returns 404. A link like
`/urban#photo-…` opens the gallery with the viewer closed as long as the
gallery still exists. With `SHOW_PLACEHOLDERS=false`, emptying
a gallery while another still has photos can make its URL return 404.
Older links like `/urban#shot-2` still open the photo currently in that position.

### Automatic gallery updates

Add or remove files in a gallery folder as usual. With JavaScript enabled,
an open gallery checks its public page about every 30 seconds while the tab
is visible and online. No extra setting or service is needed. The browser
uses the gallery's own language and cache validator. Hidden tabs pause
checks and failed requests retry automatically. With scripts disabled,
refresh the page to see changes.

Photos appear after the server publishes them. Protected originals stay
hidden while their display copies are being prepared. The gallery updates
tiles, placeholders, captions and viewer links together. Your position,
open photo, zoom, slideshow and unsent messages stay in place where possible.
The overview and language menu keep keyboard focus when the photo stays
published. If you close a shared photo, the browser's Back button reopens
it. If the photo has since been withdrawn, Back returns to the gallery in
the same language. Share previews follow the photo's current filename and
position, with the same descriptions and alternative text as a fresh visit.

Removing the open photo returns you to a nearby tile, or continues a running
slideshow if at least two photos remain. If an entire gallery disappears,
the tab clears its photos and disables navigation and language links to that
gallery. It keeps checking and restores those links when the gallery returns.

### Return to a gallery

When you come back to a gallery, Darkroom scrolls to where you stopped
browsing. Choose **Resume photo** to reopen your last full photo. You can
close a photo and scroll further down the gallery without losing that link.
If you leave with the viewer open, the gallery returns to that photo’s tile.
Shared links and explicit fragments still take you to their own destinations.
Back, Forward and reload keep the browser’s usual scroll behaviour.

Your browser keeps the gallery ID, photo IDs and a relative scroll position
for up to 12 galleries in this site's local storage. Reordering photos keeps
your place. Removed photos are skipped. Darkroom never sends these saved
positions to the server or syncs them across devices. Clear site data to
forget them on a shared device. This also clears favourites. With scripts
or storage blocked, galleries still work without this feature.

### Favourites

Open a photo and choose the heart to save it. Choose it again to remove it.
The heart in the gallery header opens **Favourites**. Review up to 20 photos
across galleries, open a photo in a new tab, remove individual photos or
choose **Clear all**. Screen readers announce each favourite’s position in
the list so matching descriptions are easier to tell apart. No setup is
needed when adding files to folders.

With [multilingual navigation](#offer-a-language-choice) enabled, the heart,
saved count, list controls and feedback follow the language of each tab.
Changing languages keeps the same list and the descriptions saved with it.
Opening a saved photo or starting an enquiry uses the language of the page
you are on, even if you saved the photo in a different language.

Choose **Enquire about favourites** to send one message about the whole list.
Only **Send** submits the selection. The email lists each photo’s current file
path and viewer link, using `PUBLIC_URL` when configured and valid. The usual
message limits apply once per enquiry. The separate **Enquire** link still
asks about just the photo on screen.
If any selected photo is unavailable, nothing is sent. Review the remaining
photos alongside your draft before sending again, or send a general message
if none remain. Sending a message leaves your local list intact.

Favourites belong to this site in this browser. There is no account, tracking
or sync across devices. The browser saves photo references, labels and small
previews made from already loaded images in local storage. If a preview can't
be made, the link still works. An open gallery removes withdrawn favourites
from that gallery when it updates. Other saved previews can outlive a removed
or replaced original. Clear the list on shared devices. Clearing site data also removes
the list, and private browsing may discard it when the session ends.

Pages with a viewer allow the two bundled scripts by their exact content
hashes alongside the browser's speculation rules. If scripts or storage are
blocked, you can still browse, share photo links and send ordinary or
single-photo enquiries.

### Rollback

Pull `ghcr.io/tobechukwu-njoku/darkroom:node-final`, set that image in your
container definition and recreate with the saved Node settings, mounts and
`content.js`. Remove any Rust-specific command or healthcheck override. To pin
the exact multi-platform Node index, use

```text
ghcr.io/tobechukwu-njoku/darkroom@sha256:2374dee55111bb2d5645666bf473a21c2af8da6e34a478b4af98ad9a36759315
```

## Behind a reverse proxy

Point the proxy at port 8080. Restrict direct access to that port and set `TRUST_PROXY=true`
only if the proxy removes untrusted forwarding headers. Narrow `TRUSTED_PROXIES` to your proxy addresses, for example
`192.0.2.10/32`. Darkroom uses the socket address when proxy trust is off.

Darkroom prefers one valid `X-Real-IP` from a trusted peer. Ensure it carries the visitor address
or remove it. Otherwise Darkroom combines repeated `X-Forwarded-For` fields, skips the configured
number of entries from the right and takes the next address. With the default skip of one,
`192.0.2.20, 192.0.2.10` selects `192.0.2.20`. Check the chain your proxy actually writes.
A missing, short or malformed chain falls back to the socket address.

## Run it without Docker

On Linux, install rustup, a C compiler, pkg-config and NASM on x86-64. The toolchain
is pinned in `rust/rust-toolchain.toml`. From the repository root run

```bash
cp .env.example .env
mkdir -p photos config
(cd rust && cargo build --release --locked)
rust/target/release/darkroom check
rust/target/release/darkroom
```

The working directory is the default app root for `.env`, `photos`, `config` and
`.cache`. To change it, pass `--app-root /path/to/site` before any command. Explicit
relative directory settings resolve from the working directory. Process variables
take precedence over `.env`.

## Development and updates

Run `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings` and
`cargo test --locked` inside `rust/`. Build the container with `docker build -t darkroom .`
from the repository root. The optional Playwright tests in `rust/tests/` use Node
on the test machine only.

Run `cargo test --locked --test pages upgrade::` inside `rust/` to check an
upgrade from v2.0.0. The regular Rust suite runs these tests with a
[synthetic site and released cache](rust/tests/fixtures/v2.0.0/README.md).
They need no registry image, Git history or running server.

[CI](.github/workflows/docker.yml) checks the Rust release and smoke-tests native
amd64 and arm64 images. Only the current main build promotes the tested images to
`:latest`, after verifying `:node-final`. Revision tags use `:sha-xxxxxxx` and version
tags such as `v1.2.3` publish `:1.2.3` and `:1.2`. The earlier `:rust-preview` stays
available. To update, pull and recreate your container with its existing settings
and volumes.

## Licence

[MIT](LICENSE). The [bundled fonts](rust/assets/README.md) use the SIL Open Font License 1.1.
