// Called by progressive.cjs on the protected, watermarked fixture.
const assert = require('node:assert/strict');

module.exports = async function filmstrip(browser, base) {
  const page = await browser.newPage({ viewport: { width: 320, height: 568 }, hasTouch: true });
  page.setDefaultTimeout(5000);
  const errors = [], requests = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', request => {
    const url = new URL(request.url());
    if (url.pathname.startsWith('/images/')) requests.push(url);
  });
  const strip = page.locator('.filmstrip');
  const shot = page.locator('.shot:target');
  const toggle = shot.locator('.thumbnails');
  const key = k => page.keyboard.press(k);
  const current = async n => {
    const link = page.locator('#shot-' + n + ' ~ .filmstrip [aria-current=true]');
    await link.waitFor();
    assert.equal(await link.getAttribute('href'), await page.locator('#tile-' + n).getAttribute('href'));
    assert.equal(await strip.locator('a').count(), 7);
    assert.equal(await page.locator('.thumbnails[aria-expanded=true]').count(), 1);
    assert(await link.evaluate(a => {
      const shot = a.closest('.shot');
      const picture = shot.querySelector('picture').getBoundingClientRect();
      const controls = shot.querySelector('.controls').getBoundingClientRect();
      const strip = a.parentElement.getBoundingClientRect();
      const r = a.getBoundingClientRect();
      return picture.height > 0 && picture.bottom <= controls.top + 1 &&
        controls.bottom <= strip.top + 1 && strip.bottom <= innerHeight + 1 &&
        r.left >= strip.left - 1 && r.right <= strip.right + 1 && r.height >= 44 &&
        a.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
    }), 'Current thumbnail and photo must fit');
  };
  try {
    await page.goto(new URL('/fauna#shot-1', base).href);
    await page.locator('.zoom:enabled').waitFor();
    assert.equal(await page.locator('.thumbnails, .filmstrip, .exhibit').count(), 0);
    // Record attempted downloads too, including those satisfied from cache.
    await page.addInitScript(() => {
      window.added = [];
      const descriptor = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'src');
      Object.defineProperty(HTMLImageElement.prototype, 'src', {
        ...descriptor, set(src) { window.added.push(src); descriptor.set.call(this, src); },
      });
    });
    await page.goto(new URL('/film', base).href);
    assert.equal(await strip.count(), 0);
    assert.deepEqual(await page.evaluate(() => window.added), []);
    // Simulate two distant, still unloaded tiles independently of each
    // engine's lazy-load distance. Only one is in the seven-item window.
    const source = await page.evaluate(() => {
      for (const i of [3, 12]) {
        for (const img of document.querySelectorAll('#tile-' + i + ' img, #shot-' + i + ' ~ picture img')) {
          Object.defineProperty(img, 'naturalWidth', { value: 0 });
        }
      }
      return document.querySelector('#tile-3 source').srcset.split(' ')[0];
    });
    await page.locator('#tile-6').scrollIntoViewIfNeeded();
    await page.waitForFunction(() => document.querySelector('#tile-6 img').naturalWidth > 0);
    await page.locator('#tile-6').tap();
    await current(6);
    assert.equal(await toggle.getAttribute('aria-label'), 'Hide thumbnails');
    assert.equal(await strip.locator(':focus').count(), 0);
    await strip.locator('a:first-child img').waitFor();
    const added = await page.evaluate(() => window.added);
    const allowed = await page.locator('.frame source').evaluateAll(sources =>
      sources.slice(2, 9).map(s => s.srcset.split(' ')[0]));
    assert(added.includes(source) && added.length <= 6 && added.every(url => allowed.includes(url)));
    assert(added.every(url => new URL(url, base).searchParams.get('w') === '400'));
    assert(await strip.locator('canvas, img').evaluateAll(thumbs =>
      thumbs.every(thumb => getComputedStyle(thumb).objectFit === 'contain')));
    await shot.locator('.favourite').tap();
    const red = await strip.locator('.saved-thumbnail[aria-current] canvas').evaluate(c =>
      Array.from(c.getContext('2d').getImageData(c.width / 2, c.height / 2, 1, 1).data));
    assert(red[0] > 180 && red[1] < 60 && red[2] < 60, 'Missing thumbnail watermark');
    await toggle.tap();
    await strip.waitFor({ state: 'detached' });
    assert.equal(await toggle.getAttribute('aria-label'), 'Show thumbnails');
    await shot.locator('.next').tap();
    await shot.locator('#shot-7').waitFor();
    assert.equal(await strip.count(), 0);
    await shot.locator('.close').tap();
    await page.locator('#tile-7:focus').waitFor();
    await page.locator('#tile-6').tap();
    await shot.locator('#shot-6').waitFor();
    assert.equal(await toggle.getAttribute('aria-expanded'), 'false');
    assert.equal(await strip.count(), 0);
    await toggle.focus();
    await key('Space');
    await current(6);
    await strip.locator('a[aria-current]:focus-visible').waitFor();
    await key('ArrowRight');
    await strip.locator('a[aria-current] + a:focus-visible').waitFor();
    await key('Enter');
    await current(7);
    await shot.locator('.next').tap();
    await current(8);
    await strip.locator('a[aria-current] + a').tap();
    await current(9);
    await page.setViewportSize({ width: 568, height: 280 });
    await current(9);
    await shot.locator('.zoom:enabled').tap();
    await page.locator('.magnified .filmstrip').waitFor();
    await current(9);
    await toggle.tap();
    await strip.waitFor({ state: 'detached' });
    await page.locator('.magnified').waitFor();
    await key('0');
    await toggle.focus();
    await key('Enter');
    await key('Escape');
    await shot.locator('.thumbnails:focus[aria-expanded=false]').waitFor();
    const selected = await page.locator('#tile-9').getAttribute('href');
    await shot.locator('.close').tap();
    await page.locator('#tile-9:focus').waitFor();
    await strip.waitFor({ state: 'detached' });

    // Hide applies only to the old document. Resume opens the new strip
    // without taking focus away from the photo.
    await page.goto(new URL('/fauna', base).href);
    await page.goto(new URL('/film', base).href);
    assert.equal(await page.locator('.viewer:visible, .filmstrip').count(), 0);
    assert.equal(await page.locator('.resume').getAttribute('href'), selected);
    await page.locator('.skip').press('Enter');
    await key('Tab');
    await page.locator('.resume:focus').press('Enter');
    await current(9);
    await page.locator('.shot:target:focus:has(#shot-9)').waitFor();
    // Scroll timelines can reveal the controls after fragment focus lands.
    await shot.locator('.close').waitFor();
    await key('Tab');
    await shot.locator('.close:focus').press('Enter');
    await page.locator('#tile-9:focus').waitFor();
    await key('Enter');
    await current(9);
    await shot.locator('.close').tap();
    await strip.waitFor({ state: 'detached' });
    assert(requests.length && requests.every(url => url.searchParams.get('w') === '400'));
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
};
