// From rust/, run cargo test --locked --test panorama -- --include-ignored
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');

async function check(page, gallery) {
  await page.goto(process.argv[2] + '/' + gallery);
  for (const [width, height, portrait] of [
    [640, 360, false], [768, 1024, false], [1440, 900, false],
    [320, 568, true], [390, 844, true],
  ]) {
    await page.setViewportSize({ width, height });
    const tiles = await page.locator('.frame').evaluateAll(links => links.map(link => {
      const img = link.querySelector('img');
      const rect = img.getBoundingClientRect();
      return {
        width: rect.width, height: rect.height, fit: getComputedStyle(img).objectFit,
        cue: getComputedStyle(link, '::after').content.includes('View full panorama'),
        caption: link.parentElement.querySelector('figcaption').textContent,
      };
    }));
    assert.deepEqual(tiles.map(t => t.caption), ['Frame 470', 'Frame 600', 'Frame 469']);
    for (const [i, tile] of tiles.entries()) {
      const cropped = portrait && i < 2;
      assert.equal(tile.fit, cropped ? 'cover' : 'contain');
      assert.equal(tile.cue, cropped);
      if (cropped) {
        assert(tile.width > width * 0.7 && tile.height > width / 2, JSON.stringify(tile));
        assert(tile.height < height);
      }
    }
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  }

  const first = page.locator('#tile-1');
  const { x, y, width, height } = await first.boundingBox();
  await page.touchscreen.tap(x + width / 2, y + height / 2);
  for (const [n, width] of [[1, 470], [2, 600]]) {
    const shot = page.locator('.shot:target:has(> #shot-' + n + ')');
    await shot.locator('.close').waitFor();
    const image = shot.locator('picture img');
    await image.evaluate(img => img.complete || new Promise(resolve => img.onload = resolve));
    assert.equal(await image.evaluate(img => img.naturalWidth), width);
    assert.equal(await image.evaluate(img => getComputedStyle(img).objectFit), 'contain');
    assert.equal(await shot.locator('.legend p').innerText(), 'Frame ' + width);
    await shot.locator(n === 1 ? '.next' : '.close').tap();
  }
  await page.locator('#tile-2:target').waitFor();
  await first.focus();
  await page.keyboard.press('Enter');
  const close = page.locator('.shot:target:has(> #shot-1) .close');
  await close.waitFor();
  await close.press('Enter');
  await page.locator('#tile-1:target').waitFor();
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      for (const javaScriptEnabled of [true, false]) {
        const page = await browser.newPage({ hasTouch: true, javaScriptEnabled });
        page.setDefaultTimeout(5000);
        for (const gallery of ['urban', 'film']) {
          try {
            await check(page, gallery);
          } catch (error) {
            console.error(engine.name(), gallery, { javaScriptEnabled });
            throw error;
          }
        }
        await page.close();
      }
    } finally {
      await browser.close();
    }
  }
})();
