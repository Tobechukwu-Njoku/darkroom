# Darkroom

A dark, glassmorphism photography portfolio: six galleries with their own layouts, a slide-out
About panel, a lightbox, and a contact form that emails you through Gmail. Photos are resized
to WebP on the fly and cached.

One container serves one portfolio. Everything personal (name, slogan, bio, location, social
links, gallery names, contact address) is set with environment variables, and photos come from
a folder, so the same image works for anyone. Run a second container for a second person.

```
ghcr.io/tobechukwu-njoku/darkroom:latest     (linux/amd64, linux/arm64)
```

## Quick start

```bash
docker run -d --name portfolio -p 8080:8080 \
  -v /path/to/photos:/photos \
  -e SITE_NAME="Ada Lovelace" \
  -e SITE_SLOGAN="Light, patience and a little luck" \
  -e ABOUT_CITY="London" -e ABOUT_COUNTRY="England" \
  -e SOCIAL_INSTAGRAM="https://instagram.com/your-handle" \
  ghcr.io/tobechukwu-njoku/darkroom:latest
```

Open http://localhost:8080. Until you add photos, every gallery shows stand-in images marked
"Placeholder".

**Unraid:** download the template from the Unraid terminal, then Docker → Add Container →
Template: *Darkroom*. Every setting below appears as a field.

```bash
wget -O /boot/config/plugins/dockerMan/templates-user/my-Darkroom.xml \
  https://raw.githubusercontent.com/Tobechukwu-Njoku/darkroom/main/unraid/Darkroom.xml
```

**Docker Compose:** see [`docker-compose.yml`](docker-compose.yml), which runs two portfolios
side by side.

## Photos

Mount a folder at `/photos` with one subfolder per gallery, plus `about/` for your profile photo:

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

- Photos are shown in file-name order, so number them (`01-`, `02-`, …).
- A gallery with photos shows only those; an empty one shows placeholders, or is hidden when
  `SHOW_PLACEHOLDERS=false`.
- Add a layout flag to the file name, before the extension:
  - `--full` (Featured): spans the full width as a visual break
  - `--isolate` (Urban): set apart on its own with breathing room
  - `--feature` (Film): singled out with extra negative space
- JPEG, PNG and WebP are resized and cached in `/app/.cache` (mount it to keep the cache across
  updates). Metadata, including GPS, is stripped from what visitors download.

## Settings

| Variable | Default | What it does |
|---|---|---|
| `SITE_NAME` | `[Your Name]` | Header, About panel, page title, email sender name |
| `SITE_SLOGAN` | *(empty)* | Line under the name; hidden when empty |
| `ABOUT_BIO` | placeholder text | Biography in the About panel |
| `ABOUT_CITY`, `ABOUT_COUNTRY` | *(empty)* | Shown as "City, Country" |
| `ABOUT_LOCATION` | *(empty)* | Free-text location; replaces city + country |
| `ABOUT_PHOTO` | first image in `about/` | Profile photo, as a path inside `/photos` |
| `SOCIAL_INSTAGRAM`, `SOCIAL_X`, `SOCIAL_FACEBOOK`, `SOCIAL_LINKEDIN`, `SOCIAL_BEHANCE`, `SOCIAL_FLICKR`, `SOCIAL_YOUTUBE`, `SOCIAL_500PX`, `SOCIAL_LINKTREE` | *(empty)* | Full `https://` URLs; each one set adds an icon. `SOCIAL_LINKTREE` takes any link-in-bio page (Linktree, Beacons, Carrd…) |
| `SOCIAL_EMAIL` | *(empty)* | An address shown as an email icon |
| `GALLERIES` | `featured,fauna,people,landscape,urban,film` | Which galleries to show, in order |
| `GALLERY_<ID>_TITLE` | per gallery | Rename a gallery, e.g. `GALLERY_FAUNA_TITLE=Wildlife` |
| `GALLERY_<ID>_TAGLINE` | per gallery | The quote under a gallery's title |
| `SHOW_PLACEHOLDERS` | `true` | `false` hides galleries that have no photos yet |
| `MARK_PLACEHOLDERS` | `true` | Small "Placeholder" tag on stand-in photos |
| `CONTACT_TO` | *(empty)* | Where contact-form messages go |
| `GMAIL_USER`, `GMAIL_APP_PASSWORD` | *(empty)* | The Gmail account that sends them (see below) |
| `SMTP_HOST`, `SMTP_PORT`, `SMTP_SECURE` | `smtp.gmail.com`, `465`, `true` | Use another mail server instead of Gmail. The Rust preview rejects non-integer or out-of-range ports at startup |
| `TRUST_PROXY` | `false` | Enable only behind a trusted proxy that replaces visitor-supplied forwarding headers (see below) |
| `PORT` | `8080` | Port inside the container |

### Running the Rust preview from another directory

Pass `darkroom --app-root /path/to/site` to set the directory containing `.env` and the default
`photos`, `config` and `.cache` paths. Without the flag, the Rust server uses the working
directory as its app root. Explicit relative values for `PHOTOS_DIR`, `CONFIG_DIR` and
`CACHE_DIR` resolve from the working directory, including values set in `.env`.
The flag also precedes the `check` and `content-js` commands.

On Unix, the Rust preview selects filename collation from the first present variable among
`LC_ALL`, `LC_MESSAGES` and `LANG` in the inherited environment. It canonicalizes locale aliases
using bundled ICU4X data. The default and tested locale pairs match Node 22.24.0 on Linux.
Other locale aliases and Unicode collation data can differ across ICU versions and platforms.

### Rust preview settings

The Node image ignores these settings. The Rust server enables the first two only for
the exact value `true`, with no surrounding whitespace.

| Variable | Default | What it does |
|---|---|---|
| `HSTS_ENABLED` | `false` | Sends `Strict-Transport-Security` for one year. Enable only on HTTPS-only sites |
| `EARLY_HINTS` | `false` | May send a font-only 103 on the first HTML response of a fresh HTTP/1.1 connection |
| `TRUST_PROXY_HOPS` | `1` | Entries to skip from the right of `X-Forwarded-For`. Integers clamp to 1–32, invalid input falls back to 1 |
| `TRUSTED_PROXIES` | loopback, RFC 1918, `fc00::/7` | Comma-separated CIDRs for the immediate proxy. An empty or invalid list trusts no peers |
| `ENCODE_CONCURRENCY` | `2` | Background image workers. Integers clamp to 1–8, invalid input falls back to 2 |
| `PUID`, `PGID` | *(unset)* | Reserved for the future container user and group |

The Rust preview serves originals immediately and prepares smaller JPEG, PNG and WebP
photos in the background as WebP and then AVIF. Requested widths are 400, 800, 1200,
1600, 2000 and 2400 px with a 2400 px height limit and no enlargement. GIF, AVIF,
inputs above 128 MiB or 100 megapixels and failed decodes keep their originals.
The preview converts supported RGB profiles to sRGB before resizing. If a detected
profile is unsupported, the preview keeps the original. Tiles and the viewer can also
use the original for detail between sizes. Only derivatives have metadata stripped.
Remove sensitive metadata before uploading.

Keep `CACHE_DIR` writable, persistent and separate from `PHOTOS_DIR`. The Rust server
resumes from `manifest.json`. On first use it removes old Node cache entries directly
in that directory (regular files named with 32 lowercase hex digits and `.webp`).
Use a dedicated cache for each site.

Gallery IDs are `featured`, `fauna`, `people`, `landscape`, `urban` and `film`; each has its
own layout.

## Contact form

The form needs three settings: `CONTACT_TO`, `GMAIL_USER` and `GMAIL_APP_PASSWORD`. Until all
three are set, it tells visitors messages can't be sent right now, and the log says why.

`GMAIL_APP_PASSWORD` is not your Gmail password. On the sending Google account, turn on
2-Step Verification, then create one under Google Account → Security → App passwords. Messages
arrive as normal emails; replying answers the visitor directly. Each visitor can send at most 5
messages per 15 minutes. Keep implicit TLS enabled. Use `SMTP_SECURE=false` only with an
isolated test server because it sends credentials and messages over plain TCP.

The Rust preview accepts a native form at `/contact`. A successful submission redirects
to `/thanks`. Errors appear with the submitted values on the contact page. JSON clients
can still post `name`, `email` and `message` to `/api/contact`. Both paths share a sliding
limit per IP address. Valid attempts count even if delivery fails or the limit is reached.
At 4,096 active addresses, new addresses must wait until a slot expires.

## Full control: your own content.js

For captions or a hand-picked photo order, mount a folder at `/config` containing a
`content.js`; it replaces everything generated from the settings. The easiest start is the
file the server generates for you:

```bash
curl http://localhost:8080/content.js > config/content.js
```

Photos in it are listed per gallery, for example
`{ src: 'images/urban/tower.jpg', w: 3, h: 4, alt: 'Clock tower', isolate: true, caption: 'Big Ben, 2024' }`
(`images/` maps to `/photos`; `w` and `h` only need the right proportions).

A `favicon.png` in the same `/config` folder replaces the built-in camera icon used for the browser tab and phone home-screen icon (a square PNG, 180 px or larger).

## Behind a reverse proxy

Point the proxy at port 8080. Restrict direct access to that port and set `TRUST_PROXY=true`
only if the proxy removes untrusted forwarding headers. Node trusts the headers from any
peer when enabled. In Rust, narrow `TRUSTED_PROXIES` to your proxy addresses, for example
`192.0.2.10/32`. Both servers otherwise use the socket address when proxy trust is off.

Rust prefers one valid `X-Real-IP` from a trusted peer. Ensure it carries the visitor address
or remove it. Otherwise Rust combines repeated `X-Forwarded-For` fields, skips the configured
number of entries from the right and takes the next address. With the default skip of one,
`192.0.2.20, 192.0.2.10` selects `192.0.2.20`. Check the chain your proxy actually writes.
A missing, short or malformed chain falls back to the socket address.

## Run it without Docker

Node 20 or newer:

```bash
npm ci
cp .env.example .env      # fill it in
node server.js            # photos are read from ./photos
```

## Updating

Pull the new image and recreate the container (on Unraid: *Check for Updates*, then
*Apply update*). Your photos and settings live outside the image.

## Development

`index.html`, `style.css` and `app.js` are the page and its six layouts; `server.js` builds the
content from the settings, serves and resizes photos, and handles the contact form;
`mailer.js` sends mail with no extra packages; `defaults.json` holds each gallery's default
title, tagline and placeholder photos. Pushes to `main` build and publish the image with
GitHub Actions (`.github/workflows/docker.yml`).

## Licence

[MIT](LICENSE)
