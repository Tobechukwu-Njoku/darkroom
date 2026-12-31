"""Offline publisher regression tests. Run with Python 3, PyYAML and Bash."""
import subprocess
import unittest
from pathlib import Path

import yaml


WORKFLOW = yaml.safe_load((Path(__file__).parents[1] / "workflows/docker.yml").read_text())
PUBLISH = WORKFLOW["jobs"]["publish"]
SCRIPT = PUBLISH["steps"][-1]["run"]
IMAGE = PUBLISH["env"]["IMAGE"]
MAIN = "refs/heads/main"

# Only built-ins and these functions are available to the actual workflow step.
STUBS = r"""
gh() { echo "$HEAD_SHA"; }
python3() {
  [[ $1 == .github/scripts/preserve_node.py ]] || exit 1
  echo verify
  HEAD_SHA=$AFTER_VERIFY
  return "$VERIFY_STATUS"
}
podman() {
  if [[ $1 == login ]]; then read -r; return; fi
  [[ $1 == manifest && $2 == push ]] || exit 1
  echo "${!#}"
}
"""


def publish(revision, head, *, after=None, failed=False, ref=MAIN, versions=()):
    tags = [*versions, "sha-" + revision[:7]]
    env = {
        "PATH": "/nonexistent", "IMAGE": IMAGE, "GH_TOKEN": "", "GITHUB_ACTOR": "test",
        "GITHUB_REPOSITORY": "test/site", "GITHUB_REF": ref, "GITHUB_SHA": revision,
        "HEAD_SHA": head, "AFTER_VERIFY": after or head, "VERIFY_STATUS": str(int(failed)),
        "TAGS": "\n".join(f"{IMAGE}:{tag}" for tag in tags),
    }
    result = subprocess.run(["/bin/bash", "-ec", STUBS + SCRIPT],
                            text=True, capture_output=True, env=env)
    if result.returncode != int(failed):
        raise AssertionError(result)
    prefix = f"docker://{IMAGE}:"
    return [line.removeprefix(prefix) for line in result.stdout.splitlines()
            if line.startswith(prefix) or line == "verify"]


class PublicationTest(unittest.TestCase):
    def test_build_identity_uses_checkout_and_utc_commit_date(self):
        script = next(step["run"] for step in WORKFLOW["jobs"]["test"]["steps"]
                      if step.get("id") == "build")
        stubs = r"""
git() {
  case "$*" in
    "rev-parse HEAD") echo 0123456789abcdef0123456789abcdef01234567 ;;
    "show -s --format=%ct HEAD") echo 86400 ;;
    *) exit 1 ;;
  esac
}
"""
        valid = ("1.2.3", "0.0.0", "1.2.3-rc.1", "1.2.3+001",
                 "10.20.30-0.01a.x-y+linux.007")
        invalid = ("private", "01.2.3", "1.02.3", "1.2.03", "1.2.3-01",
                   "1.2.3-rc.00+001", "1.2.3-+build", "1.2.3+one+two",
                   "1.2.3-rc_1", "1.2.3+build..2")
        cases = [(MAIN, "sha-0123456"), ("refs/heads/v1.2.3", "sha-0123456")]
        cases.extend(("refs/tags/v" + tag, tag) for tag in valid)
        cases.extend(("refs/tags/v" + tag, "sha-0123456") for tag in invalid)
        for ref, version in cases:
            with self.subTest(ref=ref):
                output = subprocess.check_output(
                    ["bash", "-ec", stubs + script], text=True,
                    env={"TZ": "UTC+08", "GITHUB_REF": ref, "GITHUB_OUTPUT": "/dev/null"})
                self.assertEqual(output.splitlines(), [
                    f"info=version={version} revision=0123456789ab build-date=1970-01-02",
                    f"version={version}",
                    "revision=0123456789abcdef0123456789abcdef01234567",
                    "created=1970-01-02T00:00:00Z",
                ])

    def test_late_older_build_does_not_displace_current_main(self):
        # A is publishing. C finishes checks before B, so both must stay queued.
        self.assertEqual(PUBLISH["concurrency"], {
            "group": "publish-darkroom-${{ github.ref }}", "queue": "max",
        })
        a, b, c = (letter * 40 for letter in "abc")
        self.assertEqual(publish(a, c), ["sha-aaaaaaa"])
        self.assertEqual(publish(c, c), ["sha-ccccccc", "verify", "latest"])
        self.assertEqual(publish(b, c), ["sha-bbbbbbb"])

    def test_promotion_guards_keep_the_revision(self):
        self.assertEqual(publish("aaaaaaa", "bbbbbbb"), ["sha-aaaaaaa"])
        self.assertEqual(publish("aaaaaaa", "aaaaaaa", after="bbbbbbb"), ["sha-aaaaaaa", "verify"])
        self.assertEqual(publish("aaaaaaa", "aaaaaaa", failed=True), ["sha-aaaaaaa", "verify"])

    def test_version_tags_never_promote(self):
        self.assertEqual(publish("aaaaaaa", "aaaaaaa", ref="refs/tags/v1.2.3", versions=("1.2.3", "1.2")),
                         ["1.2.3", "1.2", "sha-aaaaaaa"])


if __name__ == "__main__":
    unittest.main()
