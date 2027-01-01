// Run against the default site with Playwright and its browsers installed:
// node rust/tests/panels.cjs http://127.0.0.1:8080
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');

async function check(page, mobile) {
  const width = mobile ? 390 : 1280;
  const id = mobile ? 'menu' : 'panel-contact';
  const trigger = page.locator(`nav button[popovertarget="${id}"]:not(.close)`);
  const panel = page.locator('#' + id);
  const close = panel.locator('.close');
  const draft = panel.locator('textarea');
  const key = k => page.keyboard.press(k);
  const open = async () => {
    await key('Enter');
    await panel.locator('.close:focus').waitFor();
  };
  const restored = async () => {
    await panel.waitFor({ state: 'hidden' });
    assert.equal(new URL(page.url()).hash, '');
    assert.ok(await trigger.evaluate(e => e === document.activeElement), id);
  };

  await page.setViewportSize({ width, height: 900 });
  await page.goto(new URL('/urban', process.argv[2]).href);
  await trigger.focus();
  await open();
  if (!mobile) await draft.fill('Unsent draft');
  const tile = await page.locator('#tile-1').boundingBox();
  await page.mouse.click(tile.x + 10, tile.y + 10);
  await restored();
  await key('Tab');
  const motion = page.locator('.motion-toggle input');
  if (await motion.isVisible()) {
    await page.locator('.motion-toggle input:focus').waitFor();
    await key('Tab');
  }
  await page.locator('#tile-1:focus').waitFor();

  await trigger.focus();
  await open();
  if (!mobile) assert.equal(await draft.inputValue(), 'Unsent draft');
  await key('Escape');
  await restored();
  await open();
  await close.click();
  await restored();

  await page.setViewportSize({ width, height: 200 });
  await open();
  const link = panel.locator('a[href="/contact"]');
  const y = await page.evaluate(() => scrollY);
  await link.focus();
  assert.ok(await panel.locator('.glass').evaluate(e => e.scrollTop > 0));
  assert.equal(await page.evaluate(() => scrollY), y);
  await key('Enter');
  await page.waitForURL('**/contact');
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      const page = await browser.newPage({ javaScriptEnabled: false });
      page.setDefaultTimeout(5000);
      for (const mobile of [false, true]) await check(page, mobile);
    } catch (error) {
      throw new Error(engine.name(), { cause: error });
    } finally {
      await browser.close();
    }
  }
})();
