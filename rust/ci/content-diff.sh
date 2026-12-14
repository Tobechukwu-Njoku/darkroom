#!/usr/bin/env bash
# Checklist item 15: the Rust content model serialises byte-identically to the Node server's
# /content.js for the same environment.
#
# Runs both servers on the dev container with one environment, the same PHOTOS_DIR and an empty
# CONFIG_DIR, fetches /content.js from each and diffs the bytes. Override NODE_PORT and RUST_PORT
# to run alongside another check. Not part of CI: /content.js is retired with the next
# change, and this exists to prove the two models agree while both servers still exist.
#
#   rust/ci/content-diff.sh                # bundled defaults, every gallery empty
#   PHOTOS_DIR=/path/to/photos rust/ci/content-diff.sh
#
# One deliberate difference, and the only one: GALLERIES naming nothing that exists. Node serves
# `categories: []` there, which is the blank page checklist item 13 fixes, so the Rust server
# serves every gallery instead. The last case below asserts that difference rather than ignoring
# it; everything above it must match byte for byte.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo"
app_root="$repo"
work="$(mktemp -d)"
node_port="${NODE_PORT:-18080}"
rust_port="${RUST_PORT:-18081}"
node_pid=""
rust_pid=""

cleanup() {
  [ -n "$node_pid" ] && kill "$node_pid" 2>/dev/null || true
  [ -n "$rust_pid" ] && kill "$rust_pid" 2>/dev/null || true
  wait 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

# Two photo folders unless one is given: an empty one, and a fixture tree where some galleries
# have photos and about/ has two. The content model only reads file names, never pixels, so empty
# files exercise every path through it — which galleries count as having photos, and which file
# about/ offers first.
photos_sets=()
if [ -n "${PHOTOS_DIR:-}" ]; then
  photos_sets=("$(realpath -m -- "$PHOTOS_DIR")")
else
  mkdir -p "$work/empty"
  mkdir -p "$work/filled/film" "$work/filled/urban" "$work/filled/about"
  : >"$work/filled/film/01-roll.jpg"
  : >"$work/filled/film/10-roll.jpg"
  : >"$work/filled/film/2-roll.jpg"
  : >"$work/filled/urban/tower--isolate.jpg"
  : >"$work/filled/about/02-me.jpg"
  : >"$work/filled/about/01 me & the sea.JPG"
  : >"$work/filled/about/notes.txt"
  photos_sets=("$work/empty" "$work/filled")
fi
photos="${photos_sets[0]}"
mkdir -p "$work/config"

binary="$repo/rust/target/release/darkroom"
[ -x "$binary" ] || binary="$repo/rust/target/debug/darkroom"
if [ ! -x "$binary" ]; then
  echo "build the server first: (cd rust && cargo build --release)" >&2
  exit 2
fi

wait_for() {
  local port="$1"
  for _ in $(seq 1 100); do
    if curl -fsS "http://127.0.0.1:$port/content.js" >/dev/null 2>&1 \
      || curl -fsS "http://127.0.0.1:$port/healthz" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.1
  done
  echo "nothing came up on port $port" >&2
  return 1
}

# Every case is a list of VAR=VALUE pairs applied to both servers. They cover the settings that
# reach the model: names, the about block and its fallback chain, socials of every validity,
# gallery selection with duplicates and unknown ids, the two placeholder flags and the whitespace
# dialects.
cases=(
  ""
  "SITE_NAME=Ada Lovelace|SITE_SLOGAN=Light, patience and a little luck"
  "SITE_NAME=  padded  |SITE_SLOGAN=   "
  $'SITE_NAME= \xf0\x90\x80Y \xff \x7cSITE_SLOGAN=\xe2\x82'
  "ABOUT_BIO=Analytical engines by day.|ABOUT_CITY=London|ABOUT_COUNTRY=England"
  "ABOUT_LOCATION=Somewhere by the sea|ABOUT_CITY=London|ABOUT_COUNTRY=England"
  "ABOUT_PHOTO=portraits/me and the sea.jpg"
  "ABOUT_PHOTO=été/a#b?c.jpg"
  "SOCIAL_INSTAGRAM=https://instagram.com/handle|SOCIAL_X=not a url|SOCIAL_EMAIL=mailto:someone@example.com|SOCIAL_500PX=HTTPS://500PX.com/p/handle|SOCIAL_LINKTREE=ftp://example.com"
  "SOCIAL_EMAIL=éééé@example.org"
  "SOCIAL_X=https://example.org/walk^2|SOCIAL_FLICKR=https://example.org/walk%5E2/%5e"
  "SOCIAL_X=https://example.org/drop^/%2e%2E/keep^^/%5E^%5e?x=^%5E#^%5e|SOCIAL_FLICKR=https://example.org/drop^/..//%5E?q=^#^"
  "SOCIAL_EMAIL=someone@example|SOCIAL_FACEBOOK=//facebook.com/x|SOCIAL_FLICKR=http://example.com"
  "GALLERIES=film,urban,film"
  "GALLERIES= FILM , nope ,FAUNA "
  "GALLERIES=   "
  "GALLERY_FAUNA_TITLE=Wildlife|GALLERY_FILM_TAGLINE=Grain and patience|GALLERY_URBAN_TITLE=   "
  "SHOW_PLACEHOLDERS=false"
  "SHOW_PLACEHOLDERS=off|MARK_PLACEHOLDERS=no"
  "MARK_PLACEHOLDERS=maybe"
  "SITE_NAME=Quote \" and backslash \\ and newline"
)

# `env` execs the server, so $! is the server's own pid and killing it actually stops it. A
# subshell here would leave the server running and every later case would be answered by the
# first one's configuration, which looks like a clean pass.
start_pair() {
  local -a vars=("$@")
  port_free "$node_port" || { echo "port $node_port is already in use" >&2; exit 2; }
  port_free "$rust_port" || { echo "port $rust_port is already in use" >&2; exit 2; }
  env -i PATH="$PATH" HOME="$HOME" \
    PHOTOS_DIR="$photos" CONFIG_DIR="$work/config" CACHE_DIR="$work/cache" \
    PORT="$node_port" "${vars[@]}" node "$app_root/server.js" >"$work/node.log" 2>&1 &
  node_pid=$!
  env -i PATH="$PATH" HOME="$HOME" \
    PHOTOS_DIR="$photos" CONFIG_DIR="$work/config" CACHE_DIR="$work/cache" \
    PORT="$rust_port" "${vars[@]}" "$binary" --app-root "$app_root" >"$work/rust.log" 2>&1 &
  rust_pid=$!
  wait_for "$node_port" || { cat "$work/node.log" >&2; exit 2; }
  wait_for "$rust_port" || { cat "$work/rust.log" >&2; exit 2; }
}

stop_pair() {
  for pid in "$node_pid" "$rust_pid"; do
    [ -n "$pid" ] && kill "$pid" 2>/dev/null || true
  done
  node_pid=""
  rust_pid=""
  for port in "$node_port" "$rust_port"; do
    for _ in $(seq 1 50); do
      port_free "$port" && break
      sleep 0.1
    done
    port_free "$port" || { echo "port $port never came free" >&2; exit 2; }
  done
}

port_free() {
  ! curl -fsS --connect-timeout 1 --max-time 2 "http://127.0.0.1:$1/healthz" >/dev/null 2>&1 \
    && ! curl -fsS --connect-timeout 1 --max-time 2 "http://127.0.0.1:$1/content.js" >/dev/null 2>&1
}

failures=0
comparisons=0
compare_content() {
  local label="$1"
  shift
  comparisons=$((comparisons + 1))
  start_pair "$@"
  curl -fsS "http://127.0.0.1:$node_port/content.js" >"$work/node.js"
  curl -fsS "http://127.0.0.1:$rust_port/content.js" >"$work/rust.js"
  stop_pair
  if cmp -s "$work/node.js" "$work/rust.js"; then
    echo "ok   $label"
  else
    failures=$((failures + 1))
    echo "DIFF $label"
    diff -u "$work/node.js" "$work/rust.js" | head -40 || true
  fi
}

for photos in "${photos_sets[@]}"; do
  echo "── photos: $photos"
  for case in "${cases[@]}"; do
    # Split the fixture without interpreting malformed UTF-8 in the inherited value.
    LC_ALL=C IFS='|' read -r -a vars <<<"$case"
    compare_content "${case:-<defaults>}" "${vars[@]}"
  done
done

# Each pair puts the disputed names first in About independently of other files.
for ordering in accent numeric numeric-tie case; do
  case "$ordering" in
    accent) first=é.jpg; second=z.jpg; expected='%C3%A9.jpg' ;;
    numeric) first=2.jpg; second=10.jpg; expected=2.jpg ;;
    numeric-tie) first=2.jpg; second=02.jpg; expected=02.jpg ;;
    case) first=A.jpg; second=a.jpg; expected=a.jpg ;;
  esac
  photos="$work/$ordering"
  mkdir -p "$photos/about"
  touch "$photos/about/$first" "$photos/about/$second"
  compare_content "About fallback ($ordering)"
  if ! grep -Fq "\"photo\": \"images/about/$expected\"" "$work/node.js"; then
    echo "DIFF Node chose an unexpected About fallback for $ordering (expected $expected)"
    failures=$((failures + 1))
  fi
done
# Unix permits bytes outside UTF-8. Both servers count those gallery entries and encode
# the decoded About name with a replacement character in the generated URL.
photos="$work/non-utf8"
mkdir -p "$photos/about" "$photos/film"
touch "$photos/about/"$'\xff.jpg' "$photos/film/"$'\xff.jpg'
compare_content "non-UTF-8 gallery and portrait" "SHOW_PLACEHOLDERS=false"
if ! grep -Fq '"photo": "images/about/%EF%BF%BD.jpg"' "$work/node.js" \
  || ! grep -Fq '"id": "film"' "$work/node.js" \
  || grep -Fq '"id": "featured"' "$work/node.js"; then
  echo "DIFF Node did not use the expected decoded portrait and filtered gallery"
  failures=$((failures + 1))
fi

photos="$work/localized"
mkdir -p "$photos/about"
touch "$photos/about/ä.jpg" "$photos/about/z.jpg"
compare_localized() {
  local label="$1" expected="$2"
  shift 2
  compare_content "$label" "$@"
  if ! grep -Fq "\"photo\": \"images/about/$expected\"" "$work/node.js"; then
    echo "DIFF Node chose an unexpected About fallback for $label (expected $expected)"
    failures=$((failures + 1))
  fi
}
compare_localized "locale unset" '%C3%A4.jpg'
compare_localized "Swedish LANG" z.jpg "LANG=sv_SE.UTF-8"
compare_localized "LC_MESSAGES over LANG" z.jpg "LC_MESSAGES=sv_SE.UTF-8" "LANG=en_US.UTF-8"
compare_localized "LC_ALL over LC_MESSAGES" '%C3%A4.jpg' "LC_ALL=C.UTF-8" "LC_MESSAGES=sv_SE.UTF-8" "LANG=sv_SE.UTF-8"
compare_localized "empty LC_ALL" '%C3%A4.jpg' "LC_ALL=" "LANG=sv_SE.UTF-8"
compare_localized "invalid LC_ALL" '%C3%A4.jpg' "LC_ALL=bad!" "LANG=sv_SE.UTF-8"
compare_localized "LC_CTYPE and LANGUAGE do not select collation" '%C3%A4.jpg' "LC_CTYPE=sv_SE.UTF-8" "LANGUAGE=sv_SE"

compare_localized "legacy Swedish swe_SE" z.jpg "LANG=swe_SE"
compare_localized "modern Swedish sv_SE" z.jpg "LANG=sv_SE"

photos="$work/hebrew-collation"
mkdir -p "$photos/about"
touch "$photos/about/a.jpg" "$photos/about/א.jpg"
compare_localized "legacy Hebrew iw_IL" '%D7%90.jpg' "LANG=iw_IL"
compare_localized "modern Hebrew he_IL" '%D7%90.jpg' "LANG=he_IL"

photos="$work/nynorsk-collation"
mkdir -p "$photos/about"
touch "$photos/about/z.jpg" "$photos/about/æ.jpg"
compare_localized "legacy Nynorsk no_NO_NY" z.jpg "LANG=no_NO_NY"
compare_localized "modern Nynorsk nn_NO" z.jpg "LANG=nn_NO"

photos="$work/serbian-collation"
mkdir -p "$photos/about"
touch "$photos/about/č.jpg" "$photos/about/ć.jpg"
compare_localized "legacy Serbo-Croatian sh_RS" '%C4%8D.jpg' "LANG=sh_RS"
compare_localized "Serbian Latin sr_Latn_RS" '%C4%8D.jpg' "LANG=sr_Latn_RS"
compare_localized "root order for the same filenames" '%C4%87.jpg' "LANG=C"

photos="$work/posix-collation"
mkdir -p "$photos/about"
touch "$photos/about/a.jpg" "$photos/about/Z.jpg"
compare_localized "en_US_POSIX uses en-US collation" a.jpg "LANG=en_US_POSIX"
compare_localized "en_US_POSIX.UTF-8 uses en-US collation" a.jpg "LANG=en_US_POSIX.UTF-8"

# A private fixture root keeps the repository's .env untouched. Run both servers from
# another directory so .env loading also exercises the explicit app root.
app_root="$work/dotenv-app"
mkdir -p "$app_root" "$work/dotenv-cwd"
cp "$repo/server.js" "$repo/mailer.js" "$repo/defaults.json" "$app_root/"
ln -s "$repo/node_modules" "$app_root/node_modules"
cd "$work/dotenv-cwd"
photos="${photos_sets[0]}"
printf '# invalid comment byte: \xff\nSITE_NAME=Name \xff\n' >"$app_root/.env"
compare_content "dotenv replacement decoding"
if ! grep -Fq '"name": "Name �"' "$work/node.js"; then
  echo "DIFF Node did not decode the dotenv value with replacement"
  failures=$((failures + 1))
fi
printf 'SITE_NAME=before\u2028after\nSITE_SLOGAN=before\rafter\nABOUT_BIO=\u2029Valid edge whitespace\n' >"$app_root/.env"
compare_content "dotenv embedded line terminators"
if ! grep -Fq '"name": "[Your Name]"' "$work/node.js" \
  || ! grep -Fq '"slogan": ""' "$work/node.js" \
  || ! grep -Fq '"bio": "Valid edge whitespace"' "$work/node.js"; then
  echo "DIFF Node did not apply the expected dotenv line grammar"
  failures=$((failures + 1))
fi
printf 'SITE_NAME="Before\0after"\nSITE_SLOGAN="\0after"\nABOUT_BIO=From file\0ignored\nABOUT_LOCATION=After NUL\n' >"$app_root/.env"
compare_content "dotenv NUL truncation and inherited precedence" "ABOUT_BIO=From process"
if ! grep -Fq '"name": "Before"' "$work/node.js" \
  || ! grep -Fq '"slogan": ""' "$work/node.js" \
  || ! grep -Fq '"bio": "From process"' "$work/node.js" \
  || ! grep -Fq '"location": "After NUL"' "$work/node.js"; then
  echo "DIFF Node did not apply the expected dotenv NUL truncation and precedence"
  failures=$((failures + 1))
fi
rm -- "$app_root/.env"
ln -s missing.env "$app_root/.env"
compare_content "dangling dotenv is optional" "SITE_NAME=Inherited name"
cd "$repo"
app_root="$repo"
photos="${photos_sets[0]}"

# The one intended divergence, asserted in both directions.
start_pair "GALLERIES=nope,also-nope"
curl -fsS "http://127.0.0.1:$node_port/content.js" >"$work/node.js"
curl -fsS "http://127.0.0.1:$rust_port/content.js" >"$work/rust.js"
stop_pair
if grep -q '"categories": \[\]' "$work/node.js" && ! grep -q '"categories": \[\]' "$work/rust.js"; then
  echo "ok   GALLERIES=nope,also-nope (intended difference: item 13's blank-page fix)"
else
  failures=$((failures + 1))
  echo "DIFF GALLERIES=nope,also-nope did not behave as item 13 describes"
fi

echo
if [ "$failures" -eq 0 ]; then
  echo "$comparisons content responses match byte for byte, plus the one intended difference"
else
  echo "$failures environment(s) differ"
fi
exit "$failures"
