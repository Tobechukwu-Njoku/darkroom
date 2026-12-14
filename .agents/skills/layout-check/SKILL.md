---
name: layout-check
description: Check Darkroom photo layouts against the approved design using headless screenshots at mobile, tablet and desktop widths.
---

Read workspace AGENTS.md and HANDOFF.md, then use the development runner and commands in `context/reference.md`. Read `notes/rust-rewrite/layout-study.md` and the per-gallery notes it links to for the approved photo arrangements.

Build and run the branch on CT 304 using shareable photo fixtures. Use a headless browser there to capture every site page at viewport widths of 360, 768, 1280 and 1920 CSS pixels. Wait for images to load, scrolling as needed for lazy-loaded photos before taking full-page screenshots. Compare the screenshots with the intended ordering, grouping, cropping and responsive arrangement. Record any fixture gaps that limit the comparison.

Report short findings by page and width, with screenshot paths and the intended versus observed layout. Keep evidence public-safe and stop the site process or container you started.
