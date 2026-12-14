#!/usr/bin/env bash
set -euo pipefail

container=$(docker run -d -p 127.0.0.1::8080 "${1:?pass the image tag}")
trap 'docker rm -f "$container" >/dev/null' EXIT
base="http://$(docker port "$container" 8080/tcp)"
fetch() {
  local path="$1"
  shift
  curl --fail --silent --show-error --max-time 5 "$@" "$base/$path"
}

for _ in $(seq 1 20); do
  if content=$(fetch content.js 2>/dev/null); then
    break
  fi
  sleep 0.5
done

if [[ -z "${content:-}" ]]; then
  docker logs "$container" >&2
  exit 1
fi
page=$(fetch '')
[[ $page == *'<title>'* ]]
placeholders=$(node -e '
  const content = require("node:fs").readFileSync(0, "utf8").trimEnd();
  const match = /^window\.PORTFOLIO = ([\s\S]+);$/.exec(content);
  if (!match) throw new Error("Expected generated portfolio content");
  const model = JSON.parse(match[1]);
  const galleryPaths = model.categories.flatMap(category =>
    category.photos.filter(photo => photo.placeholder).map(photo => photo.src));
  if (galleryPaths.length === 0) throw new Error("Expected gallery placeholders");
  const paths = new Set([model.about.photo, ...galleryPaths]);
  for (const path of paths) {
    if (typeof path !== "string" || !/^assets\/placeholders\/tile-[1-6]\.svg$/.test(path)) {
      throw new Error("Expected a local placeholder SVG");
    }
  }
  process.stdout.write([...paths].join("\n"));
' <<<"$content")
while IFS= read -r placeholder; do
  response=$(fetch "$placeholder" --write-out $'\n%{content_type}')
  mime=${response##*$'\n'}
  svg=${response%$'\n'*}
  if [[ $mime != image/svg+xml || ! $svg =~ ^'<svg '.*'</svg>'[[:space:]]*$ ]]; then
    echo "Expected an SVG response for $placeholder" >&2
    exit 1
  fi
done <<<"$placeholders"
