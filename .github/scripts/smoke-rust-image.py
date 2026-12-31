"""Inspect the image archive, then serve synthetic photos over loopback."""
import io
import json
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
from contextlib import contextmanager
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlsplit


def docker(*args):
    return subprocess.check_output(["docker", *args], text=True, stderr=subprocess.STDOUT).strip()


def check_labels(labels, expected_build):
    """The labels update tools read must name the same build as the startup log."""
    expected = dict(part.split("=", 1) for part in expected_build.split())
    if expected["version"] == "local":
        return
    label = "org.opencontainers.image."
    assert labels[label + "version"] == expected["version"], labels
    revision, created = labels[label + "revision"], labels[label + "created"]
    assert len(revision) == 40 and revision.startswith(expected["revision"]), labels
    assert created.startswith(expected["build-date"] + "T"), labels


def inspect_image(image, arch, root, expected_build):
    (info,) = json.loads(docker("image", "inspect", image))
    assert info["Architecture"] == arch
    config = info["Config"]
    assert config["User"] == "99:100"
    assert config["WorkingDir"] == "/app"
    assert config["Healthcheck"]["Test"] == ["CMD", "/darkroom", "--healthcheck"]
    assert "8080/tcp" in config["ExposedPorts"]
    check_labels(config["Labels"], expected_build)
    # Docker can supply missing paths at runtime. Inspect the staged filesystem.
    archive = f"image-{arch}.tar"
    docker("save", "-o", archive, image)
    with tarfile.open(archive) as saved:
        (manifest,) = json.load(saved.extractfile("manifest.json"))
        layer, *extra = manifest["Layers"]
        # WORKDIR can emit an empty layer even when /app already exists.
        for name in extra:
            with tarfile.open(fileobj=saved.extractfile(name)) as workdir:
                assert not workdir.getmembers(), name
        with tarfile.open(fileobj=saved.extractfile(layer)) as fs:
            assert sorted(fs.getnames()) == ["app", "app/.cache", "config", "darkroom", "photos", "tmp"]
            for name, mode in [("photos", 0o755), ("config", 0o755), ("app/.cache", 0o775), ("tmp", 0o1777)]:
                entry = fs.getmember(name)
                assert entry.isdir() and entry.mode == mode, entry
                if name != "tmp":
                    assert (entry.uid, entry.gid) == (99, 100), entry
            binary = root / "darkroom"
            binary.write_bytes(fs.extractfile("darkroom").read())
            elf = subprocess.check_output(["readelf", "-l", "-d", binary], text=True)
            assert "INTERP" not in elf and "NEEDED" not in elf


def fetch(base, path):
    with urllib.request.urlopen(base + path, timeout=5) as response:
        assert response.status == 200 and response.url == base + path, path
        return response.read()


@contextmanager
def serve(image, *args, port=8080):
    container = docker("run", "-d", "-p", f"127.0.0.1::{port}", "--health-interval=1s",
                       *args, image)
    try:
        base = "http://" + docker("port", container, f"{port}/tcp")
        for _ in range(60):
            state = json.loads(docker("inspect", "-f", "{{json .State}}", container))
            if not state["Running"]:
                raise RuntimeError("preview exited")
            if state["Health"]["Status"] == "healthy":
                break
            time.sleep(0.5)
        else:
            raise RuntimeError(state["Health"])
        assert fetch(base, "/healthz") == b"ok\n"
        yield base, docker("logs", container), container
    except Exception:
        print(docker("logs", container), file=sys.stderr)
        raise
    finally:
        docker("rm", "-f", container)


class Page(HTMLParser):
    def __init__(self, html):
        super().__init__()
        self.text = {}
        self.photos = []
        self.main = self.frame = False
        self.feed(html.decode())

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "main":
            self.main = True
        if tag == "a":
            self.frame = attrs.get("class") == "frame"
        if self.main and tag == "img" and (self.frame or attrs.get("class") == "portrait"):
            self.photos.append(attrs["src"])

    def handle_endtag(self, tag):
        if tag == "main":
            self.main = False
        if tag == "a":
            self.frame = False

    def handle_data(self, data):
        if self.lasttag in ("title", "h1"):
            self.text[self.lasttag] = data


def check_pages(base, photos):
    galleries = ["featured", "fauna", "people", "landscape", "urban", "film"]
    pages = {"/" + key: (key.title(), key) for key in galleries}
    pages["/"] = pages["/index.html"] = pages["/featured"]
    pages.update({"/about": ("About", "about"), "/contact": ("Contact", None),
                  "/thanks": ("Thank you", None), "/sitemap": ("Site map", None)})
    for path, (title, folder) in pages.items():
        page = Page(fetch(base, path))
        expected = sorted((photos / folder).glob("*.jpeg")) if folder else []
        heading = "Say hello" if path == "/contact" else title
        assert page.text == {"title": title + " · Camera Test", "h1": heading}, (path, page.text)
        assert [urlsplit(src).path for src in page.photos] == [
            "/images/" + str(file.relative_to(photos)) for file in expected
        ], (path, page.photos)
        for src, file in zip(page.photos, expected):
            assert fetch(base, src) == file.read_bytes(), (path, src)
        print(path, page.text["title"], heading, len(expected))


def smoke(image, arch, root, expected_build):
    inspect_image(image, arch, root, expected_build)
    photos, config, cache = (root / key for key in ["photos", "config", "cache"])
    config.mkdir()
    (config / "content.js").write_text('window.PORTFOLIO = {"name":"Legacy"};')
    (config / "content.json").write_text('{"name":"Camera Test"}')
    for folder in ["featured", "fauna", "people", "landscape", "urban", "film", "about"]:
        dest = photos / folder
        dest.mkdir(parents=True)
        for name in (["square"] if folder == "about" else ["square", "wide"]):
            file = f"{name}.jpeg"
            (dest / file).write_bytes((Path("rust/tests/fixtures") / file).read_bytes())
    mounts = ["-v", f"{photos}:/photos:ro", "-v", f"{config}:/config:ro"]
    cache.mkdir()
    # Only this disposable directory is writable by the fixture helper.
    helper = ["run", "--rm", "--network=none", "-v", f"{cache}:/cache",
              "alpine@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc"]
    try:
        docker(*helper, "sh", "-ec", "chown 99:100 /cache && chmod 775 /cache")
        with serve(image, *mounts, "-v", f"{cache}:/app/.cache",
                   "-e", "CACHE_DIR=.cache", "-e", "PUID=1234") as (base, log, _):
            assert expected_build and log.count(f"Darkroom {expected_build}") == 1
            assert "Supports gallery layouts, photo captions, watermarks and publication checks" in log
            assert "PUID/PGID ignored" in log and "uid=99 gid=100" in log
            assert "Camera Test" not in log and "content.json overrides" in log
            assert "contact form is OFF" in log and "temporary cache" not in log
            assert "content.js is no longer read" in log
            check_pages(base, photos)
            for n in range(1, 7):
                path = f"/assets/placeholders/tile-{n}.svg"
                with urllib.request.urlopen(base + path, timeout=5) as response:
                    assert response.headers.get_content_type() == "image/svg+xml", path
                    assert response.read() == Path(path[1:]).read_bytes(), path
            manifest = (cache / "manifest.json").stat()
            assert (manifest.st_uid, manifest.st_gid) == (99, 100)
        with serve(image, *mounts, "-v", f"{cache}:/app/.cache:ro", "--user", "0:0",
                   "-e", "PUID=1234", "-e", "PGID=1235", "-e", "PORT=8090", port=8090) as (base, log, container):
            assert "cache not writable (uid=1234 gid=1235 owner=99:100 mode=0775)" in log
            assert "WARN" in log and "using temporary cache" in log and "/app/.cache" in log
            assert b"Camera Test" in fetch(base, "/")
            # Inspect the actual writer credentials in the private fallback.
            archive = subprocess.check_output(["docker", "cp", f"{container}:/tmp", "-"])
            with tarfile.open(fileobj=io.BytesIO(archive)) as tmp:
                (manifest,) = [entry for entry in tmp if entry.name.endswith("/manifest.json")]
                assert (manifest.uid, manifest.gid) == (1234, 1235)
    finally:
        docker(*helper, "chown", f"{root.stat().st_uid}:{root.stat().st_gid}", "/cache")
    for args, error in [
        ([image, "--healthcheck"], "healthcheck failed"),
        (["--user", "0:0", "-e", "PUID=0", image, "check"], "invalid PUID"),
        (["--user", "0:0", "-e", "PGID=bad", image, "check"], "invalid PGID"),
        (["--user", "0:0", "--cap-drop=SETGID", image, "check"], "cannot set process credentials"),
    ]:
        try:
            docker("run", "--rm", "--network=none", *args)
        except subprocess.CalledProcessError as exc:
            assert error in exc.output, exc.output
        else:
            raise AssertionError(args)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        expected = sys.argv[3] if len(sys.argv) > 3 else "version=local revision=unknown build-date=unknown"
        smoke(sys.argv[1], sys.argv[2], Path(directory), expected)
