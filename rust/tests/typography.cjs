// Start the default galleries with e.g. TYPOGRAPHY=gallery and a long SITE_NAME.
// node rust/tests/typography.cjs http://127.0.0.1:8080 gallery
// Add "appearance" for the example appearance.json with a valid logo.png.
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');

const base = new URL(process.argv[2]);
const preset = process.argv[3] || 'modern';
const appearance = process.argv[4] === 'appearance';
const [heading, body] = {
  modern: ['Inter', 'Inter'],
  editorial: ['Playfair Display', 'Source Sans 3'],
  gallery: ['Cormorant Garamond', 'Inter'],
  scandinavian: ['Manrope', 'Manrope'],
  cinematic: ['Bodoni Moda', 'DM Sans'],
  documentary: ['Libre Baskerville', 'Source Sans 3'],
  analog: ['Space Grotesk', 'IBM Plex Mono'],
  natural: ['Lora', 'Nunito Sans'],
}[preset];

async function check(page, width) {
  const fonts = new Set();
  const external = [];
  page.on('request', request => {
    const url = new URL(request.url());
    if (/^https?:$/.test(url.protocol) && url.origin !== base.origin) external.push(url.href);
    if (request.resourceType() === 'font') fonts.add(url.href);
  });
  const family = async (selector, expected) => {
    const actual = await page.locator(selector).first().evaluate(el =>
      getComputedStyle(el).fontFamily.split(',')[0].replace(/["']/g, '').trim());
    assert.equal(actual, expected, selector);
  };
  const fits = async selector => {
    const boxes = await page.locator(selector).evaluateAll(nodes => nodes.map(el => {
      const { left, right, width } = el.getBoundingClientRect();
      return { left, right, width, overflow: el.scrollWidth - el.clientWidth };
    }));
    assert.ok(boxes.length, selector);
    for (const box of boxes) {
      assert.ok(box.width && box.left >= -1 && box.right <= width + 1 && box.overflow <= 1,
        selector + ' ' + JSON.stringify(box));
    }
  };
  await page.goto(new URL('/featured', base).href);
  await page.waitForFunction(() => [...document.fonts].every(font => font.status === 'loaded'));
  const preloads = await page.locator('link[as=font]').evaluateAll(links => links.map(l => l.href));
  assert.equal(preloads.length, new Set([heading, body]).size);
  assert.deepEqual(fonts, new Set(preloads));
  await family('.brand__name', heading);
  await family('h1', heading);
  await family('#panel-about h2:last-of-type', heading);
  await family('body', body);
  await fits('.brand__name, h1');
  if (appearance) {
    const logo = page.locator('.brand__logo');
    await fits('.brand__logo');
    assert.equal(await logo.getAttribute('alt'), '');
    assert.ok(await logo.evaluate(img => img.complete && img.naturalWidth > 0));
    assert.equal((await logo.boundingBox()).height, width <= 820 ? 48 : 56);
    assert.equal(await page.locator('meta[name=theme-color]').getAttribute('content'), '#05111d');
    assert.equal(await page.locator('body').evaluate(el => getComputedStyle(el).backgroundColor),
      'rgb(5, 17, 29)');
    assert.equal(await page.locator('.brand__name').evaluate(el => getComputedStyle(el).fontSize),
      width === 320 ? '18px' : '24px');
    assert.equal(await page.locator('.book').evaluate(el => getComputedStyle(el).gap), '16px');
    assert.ok(await page.locator('.book img').evaluateAll(images =>
      images.every(img => getComputedStyle(img).borderRadius === '8px')));
    await fits('.frame');
  }
  if (width <= 820) {
    const name = await page.locator('.brand__name').boundingBox();
    const menu = await page.locator('button.menu').boundingBox();
    assert.ok(name.x + name.width <= menu.x, 'name overlaps menu');
    await page.locator('button.menu').click();
    await fits('#menu .nav__link, #menu .close');
    await page.keyboard.press('Escape');
  }
  await family('.nav__link', body);
  if (width > 820) await fits('nav > .nav__list .nav__link');
  await page.locator('#tile-1').click();
  const shot = page.locator('.shot').first();
  await shot.locator('.enquire').waitFor();
  if (appearance) {
    assert.equal(await shot.locator('img').evaluate(img => getComputedStyle(img).borderRadius), '0px');
  }
  await family('.legend', body);
  await fits('.shot:first-child :is(.close, .controls a, .legend)');
  const close = await shot.locator('.close').boundingBox();
  const actions = await shot.locator('.photo-actions').boundingBox();
  assert.ok(actions.x + actions.width < close.x, 'actions overlap close');
  await shot.locator('.enquire').click();
  await page.waitForURL('**/contact?photo=*');
  await family('main input:not([type=hidden])', body);
  await family('main textarea', body);
  await family('main h1', heading);
  await fits('main h1, main textarea, main button');
  if (appearance) {
    await page.goto(new URL('/film', base).href);
    await fits('.frame');
    assert.equal(await page.locator('.strip').first().evaluate(el => getComputedStyle(el).gap), '16px');
    assert.ok(await page.locator('.frame img').evaluateAll(images =>
      images.every(img => getComputedStyle(img).borderRadius === '0px')));
  }
  assert.deepEqual(fonts, new Set(preloads));
  assert.deepEqual(external, []);
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      for (const width of [320, 821, 1280]) {
        const page = await browser.newPage({
          viewport: { width, height: width === 320 ? 568 : 900 },
          javaScriptEnabled: false, reducedMotion: 'reduce',
        });
        page.setDefaultTimeout(5000);
        try {
          await check(page, width);
        } catch (error) {
          throw new Error([preset, engine.name(), width].join(' '), { cause: error });
        } finally {
          await page.close();
        }
      }
    } finally {
      await browser.close();
    }
  }
})();
