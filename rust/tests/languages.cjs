// cargo test --locked --test pages multilingual_browsers -- --ignored
// Or node tests/languages.cjs ORIGIN
// MULTILINGUAL=true HOME_PAGE=covers GALLERIES=film,urban PUBLIC_URL set.
// Use two synthetic photos in film and one in urban.
// For --authored, use film/a.jpg, film/b.jpg and fixtures/translations.json
// as config/content.json. Wait for both photographs before starting.
const assert = require('node:assert/strict');
const favourites = require('./favourites-languages.cjs');
const viewer = require('./viewer-languages.cjs');
const { chromium, firefox, webkit } = require('playwright');
const origin = process.argv[2];
const authored = process.argv.includes('--authored') && require('./fixtures/translations.json').translations;
const names = {
  en: 'English', fr: 'Français', es: 'Español', de: 'Deutsch', it: 'Italiano',
};

async function check(browser, javaScriptEnabled) {
  const page = await browser.newPage({
    javaScriptEnabled, viewport: { width: 320, height: 568 },
  });
  page.setDefaultTimeout(7000);
  const language = page.locator('body > .languages');
  const shot = page.locator('.shot:target');
  const checkShotLanguage = async code => {
    // Check the effective language of the content and the surrounding controls.
    const matches = await shot.evaluate((group, [lang, scripts]) => {
      const selected = ':lang(' + lang + ')';
      const controls = ['.close', '.prev', '.next', '.permalink', '.enquire', '.share-status'];
      if (scripts) controls.push('.play', '.zoom', '.thumbnails', '.exhibit');
      return {
        group: group.matches('[role="group"]' + selected),
        image: group.querySelector('picture img').matches(selected),
        legend: group.querySelector('.legend p')?.matches(selected),
        heart: group.querySelector('.favourite').matches(selected),
        feedback: group.querySelector('.saved').matches(selected),
        switcher: group.querySelector('.photo-language summary').matches(selected),
        mismatches: controls.filter(selector => !group.querySelector(selector)?.matches(selected)),
      };
    }, [code, javaScriptEnabled]);
    assert.deepEqual(matches, {
      group: true, image: true, legend: true, heart: true, feedback: true, switcher: true, mismatches: [],
    }, code + ' with scripts ' + javaScriptEnabled);
  };
  const inside = async locator => {
    const boxes = await locator.evaluateAll(nodes => nodes.map(node =>
      node.getBoundingClientRect().toJSON()));
    assert(boxes.length);
    for (const box of boxes) {
      assert(box.width && box.left >= 0 && box.right <= 320, JSON.stringify(box));
    }
  };
  await page.goto(new URL('/?source=discard', origin).href);
  for (const [code, name] of Object.entries(names)) {
    const suffix = code === 'en' ? '' : '?lang=' + code;
    const link = language.locator('[hreflang="' + code + '"]');
    assert.equal(await link.innerText(), name);
    assert.equal(await link.getAttribute('lang'), code);
    await link.focus();
    await page.keyboard.press('Enter');
    await page.waitForURL(new URL('/' + suffix, origin).href);
    assert.equal(await page.locator('html').getAttribute('lang'), code);
    assert.equal(await language.locator('[aria-current="page"]').innerText(), name);
    await inside(language.locator('a'));
    const gallery = authored?.[code]?.galleries.film;
    const photo = gallery?.photos['b.jpg'];
    if (authored) {
      assert.equal(await page.locator('main .cover').first().locator('span').last().textContent(), gallery?.title ?? 'Film');
    }
    await page.locator('main .cover').first().click();
    await page.waitForURL(new URL('/film' + suffix, origin).href);
    if (authored) {
      assert.equal(await page.locator('main h1').textContent(), gallery?.title ?? 'Film');
      assert.equal(await page.locator('#tile-2 img').getAttribute('alt'), photo?.alt ?? 'B');
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    }
    await page.locator('.menu').click();
    await inside(page.locator('#menu a'));
    await page.locator('#close-menu').click();
    await page.locator('#tile-2').click();
    await shot.locator('.close').waitFor();
    const id = await shot.getAttribute('id');
    if (photo) {
      assert((await shot.locator('.legend').textContent()).includes(photo.caption));
      await checkShotLanguage(code);
    }
    const summary = shot.locator('.photo-language summary');
    await inside(summary);
    const close = await shot.locator('.close').boundingBox();
    const choice = await summary.boundingBox();
    assert(choice.x + choice.width <= close.x, JSON.stringify({ choice, close }));
    await summary.focus();
    await page.keyboard.press('Enter');
    await inside(shot.locator('.languages a'));
    const next = code === 'fr' ? 'de' : 'fr';
    const target = '/photo/film.' + id + '?lang=' + next + '#' + id;
    await shot.locator('[hreflang="' + next + '"]').click();
    await page.waitForURL(new URL(target, origin).href);
    assert.equal(await shot.getAttribute('id'), id);
    if (authored) {
      const selected = authored[next].galleries.film.photos['b.jpg'];
      assert.equal(await shot.locator('img').first().getAttribute('alt'), selected.alt);
      assert((await shot.locator('.legend').textContent()).includes(selected.caption));
      await checkShotLanguage(next);
    }
    assert.equal(await shot.locator('.permalink').getAttribute('href'), target);
    await shot.locator('.enquire').click();
    const input = page.locator('input[name="photo"]');
    assert.equal(await input.inputValue(), 'film.' + id);
    if (authored) {
      assert.equal(await page.locator('.enquiry img').getAttribute('alt'),
        authored[next].galleries.film.photos['b.jpg'].alt);
    }
    // Return via English so the next keyboard switch always changes the URL.
    await language.locator('[hreflang="en"]').click();
    await page.waitForURL(new URL('/contact?photo=film.' + id, origin).href);
    assert.equal(await input.inputValue(), 'film.' + id);
    await page.locator('a.enquiry').click();
    await shot.locator('.close').click();
    await page.locator('.brand').click();
    await page.waitForURL(new URL('/', origin).href);
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  }
  await page.close();
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      for (const scripts of [false, true]) await check(browser, scripts);
      await favourites(browser, origin);
      for (const scripts of [false, true]) await viewer(browser, origin, scripts);
    } catch (error) {
      throw new Error(engine.name(), { cause: error });
    } finally {
      await browser.close();
    }
  }
})();
