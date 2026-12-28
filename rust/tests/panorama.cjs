// From rust/, run cargo test --locked --test panorama -- --include-ignored
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');

// The red band on the right of the 470px fixture is outside the centred crop.
async function checkCrop(image, shifted) {
  const png = await image.screenshot({ scale: 'css' });
  const sample = await image.page().evaluateHandle(data => {
    const img = new Image();
    img.src = 'data:image/png;base64,' + data;
    return img;
  }, png.toString('base64'));
  await image.page().waitForFunction(img => img.complete, sample);
  const [red, , blue] = await sample.evaluate(img => {
    const ctx = document.createElement('canvas').getContext('2d');
    ctx.drawImage(img, 0, 0, 100, 100);
    return Array.from(ctx.getImageData(96, 50, 1, 1).data);
  });
  await sample.dispose();
  assert(shifted ? red > 200 && blue < 30 : blue > 120 && red < 30, [red, blue]);
}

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
        position: getComputedStyle(img).objectPosition,
        cue: getComputedStyle(link, '::after').content.includes('View full panorama'),
        caption: link.parentElement.querySelector('figcaption').textContent,
      };
    }));
    assert.deepEqual(tiles.map(t => t.caption), ['Frame 470', 'Frame 600', 'Frame 469']);
    for (const [i, tile] of tiles.entries()) {
      const cropped = portrait && i < 2;
      assert.equal(tile.fit, cropped ? 'cover' : 'contain');
      assert.equal(tile.position, cropped && i === 0 && gallery === 'urban' ? '90% 20%' : '50% 50%');
      assert.equal(tile.cue, cropped);
      if (cropped) {
        assert(tile.width > width * 0.7 && tile.height > width / 2, JSON.stringify(tile));
        assert(tile.height < height);
      }
    }
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  }

  const first = page.locator('#tile-1');
  await checkCrop(first.locator('img'), gallery === 'urban');
  const { x, y, width, height } = await first.boundingBox();
  await page.touchscreen.tap(x + width / 2, y + height / 2);
  for (const [n, width] of [[1, 470], [2, 600]]) {
    const shot = page.locator('.shot:target:has(> #shot-' + n + ')');
    await shot.locator('.close').waitFor();
    const image = shot.locator('picture img');
    await image.evaluate(img => img.complete || new Promise(resolve => img.onload = resolve));
    assert.equal(await image.evaluate(img => img.naturalWidth), width);
    assert.equal(await image.evaluate(img => getComputedStyle(img).objectFit), 'contain');
    assert.equal(await image.evaluate(img => getComputedStyle(img).objectPosition), '50% 50%');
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
        for (const path of ['/', '/sitemap']) {
          await page.goto(process.argv[2] + path);
          for (const gallery of ['urban', 'film']) {
            const cover = page.locator('.cover[href="/' + gallery + '"] img');
            assert.match(await cover.getAttribute('src'), /470\.png\?/);
            assert.deepEqual(await cover.evaluate(img => {
              const css = getComputedStyle(img);
              return [css.objectFit, css.objectPosition];
            }), ['cover', gallery === 'urban' ? '90% 20%' : '50% 50%']);
            await checkCrop(cover, gallery === 'urban');
          }
        }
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
