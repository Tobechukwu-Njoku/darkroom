// cargo test --locked --lib protected_viewer_preview_browsers -- --ignored
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');
const filmstrip = require('./filmstrip.cjs');
const exhibition = require('./exhibition.cjs');
const transitions = require('./transitions.cjs');
const url = new URL('/urban', process.argv[2]).href;

async function checkPreview(page, n) {
  const shot = page.locator('.shot:target:has(#shot-' + n + ')');
  const preview = shot.locator('.preview[aria-hidden=true] canvas');
  await preview.waitFor();
  assert.equal(await page.locator('.preview').count(), 1);
  assert(await shot.locator('.zoom').isDisabled());
  const box = await preview.boundingBox();
  assert.deepEqual(box, await shot.locator('picture img').boundingBox());
  const [mark, corner] = await preview.evaluate(canvas => {
    const ctx = canvas.getContext('2d');
    const pixel = (x, y) => Array.from(ctx.getImageData(x, y, 1, 1).data);
    return [pixel(canvas.width / 2, canvas.height / 2), pixel(8, 8)];
  });
  assert(mark[0] > 180 && mark[1] < 60 && mark[2] < 60, 'missing red watermark');
  assert(corner[n === 1 ? 2 : 1] > 180, 'wrong photo');
  return box;
}

async function check(browser, reducedMotion, success = true) {
  const page = await browser.newPage({ viewport: { width: 780, height: 900 }, reducedMotion });
  page.setDefaultTimeout(5000);
  const requests = [];
  page.on('request', request => {
    const u = new URL(request.url());
    if (u.pathname.startsWith('/images/')) requests.push(u);
  });
  const release = {};
  try {
    await page.goto(url);
    await page.locator('.frame img').evaluateAll(tiles => Promise.all(tiles.map(t => t.decode())));
    assert.deepEqual(requests.map(u => u.searchParams.get('w')), ['400', '400']);
    // Intercept only after the preload and gallery have used the normal cache.
    for (const n of [1, 2]) {
      const gate = new Promise(resolve => { release[n] = resolve; });
      await page.route(new RegExp('/' + n + '[.]png[?]w=800&'), async route => {
        if (await gate) await route.continue();
        else await route.fulfill({ contentType: 'image/webp', body: 'invalid' });
      });
    }
    await page.evaluate(() => {
      window.fades = 0;
      window.crossfades = 0;
      const animate = Element.prototype.animate;
      Element.prototype.animate = function (...args) {
        if (this.matches('.preview')) window.fades++;
        if (this.matches('.crossfade')) window.crossfades++;
        return animate.apply(this, args);
      };
    });
    await page.locator('#tile-1').click();
    const fit = await checkPreview(page, 1);
    const loading = page.locator('.shot:target .photo-loading[role=status]');
    await loading.waitFor();
    assert.equal(await loading.innerText(), 'Loading photo…');
    assert.deepEqual(await checkPreview(page, 1), fit);
    await page.locator('.shot:target .next').click();
    await checkPreview(page, 2);
    await loading.waitFor();
    release[1](true);
    await page.locator('.shot:has(#shot-1) .zoom:enabled').waitFor({ state: 'attached' });
    assert.equal(await loading.innerText(), 'Loading photo…');
    await checkPreview(page, 2);
    // The first photo is now ready. Return to the still pending second
    // photo and verify the fade can reveal its preview before delivery.
    await page.locator('.shot:target .prev').click();
    await page.locator('.shot:target #shot-1').waitFor();
    await page.locator('.preview').waitFor({ state: 'detached' });
    assert.equal(await page.locator('.photo-loading').count(), 0);
    await page.locator('.shot:target .next').click();
    await checkPreview(page, 2);
    await page.locator('.crossfade').waitFor({ state: 'detached' });
    assert.equal(await page.evaluate(() => window.crossfades), Number(reducedMotion !== 'reduce'));
    await checkPreview(page, 2);
    await loading.waitFor();
    await page.locator('.shot:target .close').click();
    await page.locator('.preview').waitFor({ state: 'detached' });
    assert.equal(await page.locator('.photo-loading').count(), 0);
    await page.locator('#tile-2').click();
    await checkPreview(page, 2);
    await loading.waitFor();
    release[2](success);
    await page.locator('.preview').waitFor({ state: 'detached' });
    assert.equal(await page.locator('.photo-loading').count(), 0);
    const img = page.locator('.shot:target picture img');
    assert.equal(await img.evaluate(el => el.complete && !!el.naturalWidth), success);
    assert.equal(await page.evaluate(() => window.fades), Number(success && reducedMotion !== 'reduce'));
    await page.locator('.shot:target .prev').click();
    await page.locator('.shot:target #shot-1').waitFor();
    assert.deepEqual(await img.boundingBox(), fit);
    assert.equal(await page.locator('.preview').count(), 0);
    assert.deepEqual(requests.map(u => u.searchParams.get('w')).sort(), ['400', '400', '800', '800']);
    assert.equal(new Set(requests.map(u => u.href)).size, 4);
  } finally {
    for (const resolve of Object.values(release)) resolve(true);
    await page.close();
  }
}

async function checkProtectedZoom(browser) {
  const page = await browser.newPage({ viewport: { width: 320, height: 568 }, reducedMotion: 'reduce' });
  page.setDefaultTimeout(5000);
  const requests = [];
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  try {
    await page.goto(new URL('/fauna', url).href);
    await page.locator('#tile-1').press('Enter');
    const zoom = page.locator('.zoom:enabled');
    await zoom.waitFor();
    const img = page.locator('.shot picture img');
    const detail = await img.evaluate(el => el.src);
    await page.route('**/images/**', async route => {
      requests.push(route.request().url());
      await gate;
      await route.continue();
    });
    const loading = page.locator('.photo-loading[role=status]');
    await page.clock.install();
    await page.clock.pauseAt(new Date(Date.now() + 1000));
    await zoom.press('Enter');
    await page.clock.runFor(200);
    const box = await img.boundingBox();
    assert.equal(await loading.textContent(), '', 'no immediate announcement');
    await page.clock.runFor(300);
    assert.equal(await loading.innerText(), 'Loading more detail…');
    assert.deepEqual(await img.boundingBox(), box);
    assert(await zoom.evaluate(el => el === document.activeElement));
    assert(await loading.evaluate(el => {
      const r = el.getBoundingClientRect();
      const frame = el.closest('.shot').querySelector('picture').getBoundingClientRect();
      return r.left >= 0 && r.right <= innerWidth && r.top >= frame.top && r.bottom <= frame.bottom &&
        getComputedStyle(el).pointerEvents === 'none' && !el.getAnimations().length;
    }));
    await page.keyboard.press('0');
    assert.equal(await loading.count(), 0);
    await zoom.press('Enter');
    await page.clock.runFor(500);
    assert.equal(await loading.innerText(), 'Loading more detail…');
    await page.clock.resume();
    const response = page.waitForResponse(detail);
    release();
    assert.equal((await response).headers()['content-type'], 'image/webp');
    const upgraded = page.locator('.detail img');
    await upgraded.waitFor();
    assert.equal(await loading.count(), 0);
    assert.deepEqual(requests, [detail], 'reuse the pending protected copy');
    assert(await upgraded.evaluate(el => {
      const ctx = document.createElement('canvas').getContext('2d');
      ctx.drawImage(el, 0, 0, 100, 75);
      const [red, green, blue] = ctx.getImageData(50, 37, 1, 1).data;
      return el.naturalWidth === 440 && red > 180 && green < 60 && blue < 60;
    }), 'zoom must keep the watermark');
  } finally {
    release();
    await page.close();
  }
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      await checkProtectedZoom(browser);
      await transitions(browser, url);
      await exhibition(browser, url);
      await filmstrip(browser, url);
      await require('./viewer-grid.cjs')(browser, url);
      await require('./adaptive-thumbnails.cjs')(browser, url);
      for (const motion of ['no-preference', 'reduce']) await check(browser, motion);
      await check(browser, 'no-preference', false);
    } catch (cause) {
      throw Error(engine.name(), { cause });
    } finally {
      await browser.close();
    }
  }
})();
