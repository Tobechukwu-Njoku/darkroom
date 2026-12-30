// cargo test --locked --test pages downloads_browsers -- --ignored
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');
const { checkActions } = require('./viewer-languages.cjs');
const labels = {
  en: 'Download web copy',
  fr: 'Télécharger la version web',
  es: 'Descargar la versión web',
  de: 'Webversion herunterladen',
  it: 'Scarica la versione web',
};

async function check(browser, javaScriptEnabled, width) {
  const page = await browser.newPage({ javaScriptEnabled, viewport: { width, height: 568 } });
  page.setDefaultTimeout(7000);
  for (const [code, name] of Object.entries(labels)) {
    await page.goto(new URL('/film?lang=' + code, process.argv[2]).href);
    if (width === 320 && ['es', 'it'].includes(code)) {
      await checkActions(page, code, javaScriptEnabled, true);
    }
    await page.locator('#tile-2').press('Enter');
    const shot = page.locator('.shot:target');
    const link = shot.getByRole('link', { name, exact: true });
    await link.waitFor();
    assert.equal(await link.getAttribute('lang'), code);
    assert.equal(await page.locator('a.download').count(), 1);
    const close = await shot.locator('.close').boundingBox();
    const language = await shot.locator('.photo-language summary').boundingBox();
    assert(language.x + language.width <= close.x,
      JSON.stringify({ code, width, javaScriptEnabled, language, close }));
    // Check hit targets without sending a pointer event to a native link.
    // WebKit can follow Close even in a trial click with scripting off.
    for (const action of [link, shot.locator('.close')]) {
      assert(await action.evaluate(a => {
        const box = a.getBoundingClientRect();
        return a.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
      }), JSON.stringify({ code, width, javaScriptEnabled, close }));
    }
    await shot.locator('.enquire').focus();
    await page.keyboard.press('Tab');
    await shot.locator('.download:focus').waitFor();
    const [download] = await Promise.all([page.waitForEvent('download'), page.keyboard.press('Enter')]);
    assert.match(download.suggestedFilename(), /^photo-[a-f0-9]{32}\.webp$/);
    assert.equal(await download.failure(), null);
    assert.equal(await shot.count(), 1);
    const box = await shot.locator('.close').boundingBox();
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    await page.locator('#tile-2:target').waitFor();
  }
  await page.close();
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      for (const width of [320, 393]) {
        await check(browser, false, width);
        await check(browser, true, width);
      }
    } catch (error) {
      console.error(engine.name());
      throw error;
    } finally {
      await browser.close();
    }
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
