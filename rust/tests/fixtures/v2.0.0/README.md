# Upgrade from v2.0.0

Run `cargo test --locked --test pages upgrade::` from `rust/`. The tests start
the current application in a temporary directory and exercise its HTTP router
in process. One starts with both copies and no encoder. The other omits just
the WebP, checks that the original stays private, then runs the normal watcher
and restarts with the repaired cache.

## Capture a release

This cache came from tag `v2.0.0` (`aa79c74eb1d7e9995f3b55218448d9c02ec32520`).
To cover another release, capture its own fixture in a new version directory.
Keep the old capture intact while that upgrade path is supported.

1. In a checkout of the release, run `cargo build --locked --bin darkroom`
   from `rust/`. Prepare an empty temporary site. Install `site.env` as
   `.env`, the three settings files as `config/{appearance,content,downloads}.json`
   and the synthetic `rust/tests/fixtures/wide.jpeg` as `photos/film/coast.jpg`.
2. Create an empty `cache` directory in the site. From the site directory run
   `env -i CACHE_DIR="$PWD/cache" PORT=0 /path/to/rust/target/debug/darkroom`.
   Stop the server once both the WebP and AVIF appear in `cache/manifest.json`.
3. Copy that manifest, preserving field order. Zero the source's device,
   inode and timestamp values and replace the 64 hexadecimal digits in each
   variant filename with `KEY`. Keep the byte counts and hashes unchanged.
   Store the two encoded files as decimal byte arrays keyed by format in
   `copies.json`. From the site directory this prints the arrays with Node
   (needed only for recapture).

   ```sh
   node -e '
     const fs = require("node:fs");
     const photo = require("./cache/manifest.json")["film/coast.jpg"];
     console.log(JSON.stringify(Object.fromEntries(photo.variants.map(v =>
       [v.format, [...fs.readFileSync("cache/" + v.file)]]))));
   '
   ```

4. Check the release's cache key and photo ID rules against
   [the restore helper](../../pages/upgrade.rs). They depend on filesystem
   metadata that changes with each temporary copy. Keep that calculation
   independent of the current cache writer. Run the focused tests with the
   captured files before accepting the new baseline.
