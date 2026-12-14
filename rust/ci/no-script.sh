#!/usr/bin/env bash
# Fails if any given file contains JavaScript the browser would run.
#
# The site ships zero JavaScript. The one allowed <script> is the Speculation Rules block, and only in
# exactly this form, with no other attributes:  <script type="speculationrules">
# Anything else fails: another type, a src, a second attribute, any case variant, a tag split across lines,
# a javascript: URL or an inline on…= event handler.
#
#   no-script.sh FILE...        check files (CI passes it the server's saved responses)
#   no-script.sh --self-test    every fixture under pass/ must pass and every one under fail/ must fail
set -euo pipefail

allowed='<script type="speculationrules">'

check() {
  local f=$1 bad=0 tag
  while IFS= read -r tag; do
    if [[ $tag != "$allowed" ]]; then
      echo "$f: disallowed script tag: $tag" >&2
      bad=1
    fi
  done < <(grep -oiE '<script([[:space:]/][^>]*)?>?' "$f" || true)
  if grep -qiE 'javascript:' "$f"; then
    echo "$f: javascript: URL" >&2
    bad=1
  fi
  if grep -qiE '<[a-z][^>]*[[:space:]/]on[a-z]+[[:space:]]*=' "$f"; then
    echo "$f: inline event handler" >&2
    bad=1
  fi
  return "$bad"
}

if [[ ${1:-} == --self-test ]]; then
  dir=$(dirname "$0")/no-script-fixtures
  fail=0
  for f in "$dir"/pass/*; do check "$f" || { echo "SELF-TEST: $f should pass" >&2; fail=1; }; done
  for f in "$dir"/fail/*; do
    if check "$f" 2>/dev/null; then echo "SELF-TEST: $f should fail" >&2; fail=1; fi
  done
  [[ $fail == 0 ]] && echo "no-script self-test ok"
  exit "$fail"
fi

[[ $# -gt 0 ]] || { echo "usage: $0 FILE... | --self-test" >&2; exit 2; }
status=0
for f in "$@"; do check "$f" || status=1; done
[[ $status == 0 ]] && echo "no-script: $# file(s) clean"
exit "$status"
