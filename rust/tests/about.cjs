// Run against the default site with Playwright and its browsers installed:
// node rust/tests/about.cjs http://127.0.0.1:8080
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');

async function check(page) {
  const key = k => page.keyboard.press(k);
  const focused = selector => page.locator(selector + ':focus').waitFor();
  const trigger = 'nav [popovertarget="panel-about"]';
  const drawer = page.locator('#panel-about > .panel');
  const open = async () => {
    await page.locator(trigger).focus();
    await key('Enter');
    await focused('#panel-about .close');
  };
  const fits = async (width, height) => {
    const box = await drawer.boundingBox();
    assert.ok(box.x >= 0 && width - box.x - box.width <= 13);
    assert.ok(box.width <= 421 && box.x + box.width <= width);
    assert.ok(box.y >= 0 && box.y + box.height <= height);
    assert.ok(box.height >= height - 25);
    assert.ok(await drawer.evaluate(e => e.scrollWidth <= e.clientWidth));
  };

  await page.goto(new URL('/urban', process.argv[2]).href);
  await open();
  await fits(1280, 900);
  await key('Tab');
  await focused('#panel-about a');
  await key('Escape');
  await focused(trigger);
  assert.notEqual(await page.evaluate(() => getComputedStyle(document.body).overflowY), 'hidden');
  await open();
  await key('Enter');
  await focused(trigger);
  await open();
  const tile = await page.locator('#tile-1').boundingBox();
  await page.mouse.click(tile.x + 10, tile.y + 10);
  await drawer.waitFor({ state: 'hidden' });
  assert.equal(new URL(page.url()).hash, '');
  await focused(trigger);
  await key('Tab');
  await focused('nav [popovertarget="panel-contact"]');

  await open();
  await drawer.locator('.bio').click();
  assert.ok(await drawer.isVisible());
  await page.mouse.click(tile.x + 10, tile.y + 10);
  await focused(trigger);
  await open();
  await page.locator('#panel-about .bio').evaluate(e => {
    e.textContent = 'A long biography. '.repeat(250);
  });
  for (const width of [1024, 320]) {
    await page.setViewportSize({ width, height: 360 });
    await fits(width, 360);
    const y = await page.evaluate(() => scrollY);
    await drawer.locator('a[href="/contact"]').focus();
    assert.ok(await drawer.evaluate(e => e.scrollTop > 0 &&
      getComputedStyle(e).overscrollBehaviorY === 'contain'));
    await key('PageDown');
    assert.equal(await page.evaluate(() => scrollY), y);
    assert.equal(await page.evaluate(() => getComputedStyle(document.body).overflowY), 'hidden');
  }
  await key('Escape');
  await drawer.waitFor({ state: 'hidden' });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.locator('button.menu').focus();
  await key('Enter');
  await focused('#menu .close');
  await key('Escape');
  await focused('button.menu');
  await key('Enter');
  await page.locator('#menu a[href="/about"]').focus();
  await key('Enter');
  await page.waitForURL('**/about');
  await page.locator('article.panel .bio').waitFor();
  assert.equal(await drawer.count(), 0);
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      const page = await browser.newPage({
        viewport: { width: 1280, height: 900 }, javaScriptEnabled: false,
      });
      page.setDefaultTimeout(10000);
      await check(page);
    } catch (error) {
      throw new Error(engine.name(), { cause: error });
    } finally {
      await browser.close();
    }
  }
})();
