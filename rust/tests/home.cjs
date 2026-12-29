// node tests/home.cjs ORIGIN gallery|covers
// GALLERIES=film,urban,people with a synthetic photo in each folder.
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');
const [, , origin, mode] = process.argv;
assert(['gallery', 'covers'].includes(mode));

async function check(browser, width) {
  const page = await browser.newPage({
    viewport: { width, height: 800 }, javaScriptEnabled: false, hasTouch: true,
  });
  page.setDefaultTimeout(5000);
  await page.goto(new URL('/index.html', origin).href);
  const cards = page.locator('main .cover');
  if (mode === 'covers') {
    assert.equal(await page.locator('h1').innerText(), 'Galleries');
    assert.equal(await cards.count(), 3);
    // Sample one layout so scrolling or a font swap cannot move a row between reads.
    const boxes = await cards.locator('img').evaluateAll(images =>
      images.map(image => image.getBoundingClientRect().toJSON()));
    for (const [i, name] of ['Film', 'Urban', 'People'].entries()) {
      const card = page.locator('main').getByRole('link', { name, exact: true });
      assert.equal(await card.getAttribute('href'), '/' + name.toLowerCase());
      const img = card.locator('img');
      assert(await img.evaluate(image => image.complete && image.naturalWidth > 0));
      const box = boxes[i];
      assert(box.x >= 0 && box.x + box.width <= width);
      assert(Math.abs(box.width / box.height - 1.5) < 0.01);
      assert.equal((await cards.nth(i).innerText()).trim(), name);
    }
    assert.equal(boxes[1].y === boxes[0].y, width >= 600, JSON.stringify(boxes));
    assert.equal(boxes[2].y === boxes[0].y, width >= 960, JSON.stringify(boxes));
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    if (width < 600) {
      await cards.first().tap();
    } else {
      await page.locator('main').focus();
      await page.keyboard.press('Tab');
      await page.locator('main a[href="/film"]:focus-visible').waitFor();
      await page.keyboard.press('Enter');
    }
    await page.waitForURL('**/film');
  }
  assert.equal(await cards.count(), 0);
  assert.equal(await page.locator('h1').innerText(), 'Film');
  await page.locator('#tile-1').click();
  const shot = page.locator('.shot:target');
  await shot.locator('.close').waitFor();
  assert.match(await shot.locator('.permalink').getAttribute('href'), /^\/(film#|photo\/film\.)/);
  await shot.locator('.close').click();
  await page.locator('.brand').click();
  await page.waitForURL(new URL('/', origin).href);
  assert.equal(await cards.count(), mode === 'covers' ? 3 : 0);
  await page.close();
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      for (const width of [320, 768, 1280]) await check(browser, width);
    } catch (error) {
      throw new Error(engine.name() + ' ' + mode, { cause: error });
    } finally {
      await browser.close();
    }
  }
})();
