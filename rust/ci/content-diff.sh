#!/usr/bin/env bash
# Checklist item 15: the Rust content model serialises byte-identically to the Node server's
# /content.js for the same environment.
#
# Runs both servers on the dev container with one environment, the same PHOTOS_DIR and an empty
# CONFIG_DIR, fetches /content.js from each and diffs the bytes. Node on :18080, Rust on :18081,
# as design §9 specifies for an L check. Not part of CI: /content.js is retired with the next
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
work="$(mktemp -d)"
node_port=18080
rust_port=18081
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
  photos_sets=("$PHOTOS_DIR")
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
  "ABOUT_BIO=Analytical engines by day.|ABOUT_CITY=London|ABOUT_COUNTRY=England"
  "ABOUT_LOCATION=Somewhere by the sea|ABOUT_CITY=London|ABOUT_COUNTRY=England"
  "ABOUT_PHOTO=portraits/me and the sea.jpg"
  "ABOUT_PHOTO=été/a#b?c.jpg"
  "SOCIAL_INSTAGRAM=https://instagram.com/handle|SOCIAL_X=not a url|SOCIAL_EMAIL=mailto:someone@example.com|SOCIAL_500PX=HTTPS://500PX.com/p/handle|SOCIAL_LINKTREE=ftp://example.com"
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
    PORT="$node_port" "${vars[@]}" node "$repo/server.js" >"$work/node.log" 2>&1 &
  node_pid=$!
  env -i PATH="$PATH" HOME="$HOME" \
    PHOTOS_DIR="$photos" CONFIG_DIR="$work/config" CACHE_DIR="$work/cache" \
    PORT="$rust_port" "${vars[@]}" "$binary" >"$work/rust.log" 2>&1 &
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
for photos in "${photos_sets[@]}"; do
echo "── photos: $photos"
for case in "${cases[@]}"; do
  IFS='|' read -r -a vars <<<"$case"
  # An empty case yields one empty element; drop it.
  [ "${#vars[@]}" -eq 1 ] && [ -z "${vars[0]}" ] && vars=()
  start_pair "${vars[@]}"
  curl -fsS "http://127.0.0.1:$node_port/content.js" >"$work/node.js"
  curl -fsS "http://127.0.0.1:$rust_port/content.js" >"$work/rust.js"
  stop_pair
  if cmp -s "$work/node.js" "$work/rust.js"; then
    echo "ok   ${case:-<defaults>}"
  else
    failures=$((failures + 1))
    echo "DIFF ${case:-<defaults>}"
    diff -u "$work/node.js" "$work/rust.js" | head -40 || true
  fi
done
done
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
  echo "all ${#cases[@]} environments match byte for byte across ${#photos_sets[@]} photo folder(s), plus the one intended difference"
else
  echo "$failures environment(s) differ"
fi
exit "$failures"
