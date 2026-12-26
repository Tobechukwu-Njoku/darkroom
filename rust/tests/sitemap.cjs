// Run against the default site with node rust/tests/sitemap.cjs http://127.0.0.1:8080
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');

async function check(browser, width) {
  const page = await browser.newPage({
    javaScriptEnabled: false, viewport: { width, height: 800 },
  });
  page.setDefaultTimeout(10000);
  await page.goto(new URL('/sitemap', process.argv[2]).href);
  const cards = page.locator('main .cover');
  const links = await cards.evaluateAll(nodes => nodes.map(a => a.pathname));
  assert.deepEqual(links, ['/featured', '/fauna', '/people', '/landscape', '/urban', '/film']);
  assert.equal(await page.locator('main img').count(), links.length);
  for (const card of await cards.all()) {
    assert.ok(await card.innerText());
    const image = card.locator('img');
    assert.equal(await image.getAttribute('alt'), '');
    assert.ok(await image.evaluate(img => img.complete && img.naturalWidth > 0));
    const box = await image.boundingBox();
    assert.ok(box.x >= 0 && box.x + box.width <= width);
    assert.ok(Math.abs(box.width / box.height - 1.5) < 0.01);
  }
  const first = await cards.first().boundingBox();
  const second = await cards.nth(1).boundingBox();
  assert.equal(first.y === second.y, width >= 600);
  await page.locator('main').focus();
  await page.keyboard.press('Tab');
  await page.locator('main a[href="/featured"]:focus-visible').waitFor();
  await page.keyboard.press('Tab');
  await page.locator('main a[href="/fauna"]:focus-visible').waitFor();
  await page.keyboard.press('Enter');
  await page.waitForURL('**/fauna');
  assert.equal(await page.locator('main .cover').count(), 0);
  await page.close();
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      for (const width of [320, 768, 1280]) await check(browser, width);
    } catch (error) {
      throw new Error(engine.name(), { cause: error });
    } finally {
      await browser.close();
    }
  }
})();
