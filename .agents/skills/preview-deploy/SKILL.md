---
name: preview-deploy
description: Build and run a local Darkroom container preview and verify rendered page content, titles and photo counts.
---

Read workspace AGENTS.md, HANDOFF.md and `context/reference.md` to resolve the CT 304 connection and build commands. Build the branch's container image there with a local preview tag. Run it on an available loopback port with isolated preview settings and shareable photo fixtures.

Check readiness, then visit every expected page. Check successful responses, the document title and visible heading where applicable, and the number of rendered photos against the fixture inventory and expected selections for each page. Check that the displayed photo assets load and report mismatches by page.

Stop the preview container you started. Report the build revision and per-page results using public-safe wording. Keep private hostnames, paths and production details out of reports and omit AI attribution.
