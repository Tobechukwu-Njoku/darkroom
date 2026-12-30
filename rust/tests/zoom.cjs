// From rust/ with Playwright installed:
// cargo test --locked --lib viewer_zoom_browsers -- --ignored
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');
const url = new URL('/film', process.argv[2]).href;
const first = '.shot:has(#shot-1)';
const image = first + ' picture:not(.detail) img';
const zoom = first + ' .zoom';

async function open(browser, viewport, options = {}) {
  const page = await browser.newPage({ viewport, ...options });
  page.setDefaultTimeout(5000);
  const requests = [];
  page.on('request', request => {
    const u = new URL(request.url());
    if (u.searchParams.has('original')) requests.push(u);
  });
  await page.goto(url);
  await page.locator('#tile-1').click();
  await page.locator(zoom).waitFor();
  await page.locator(image).evaluate(img => img.decode());
  assert.equal(requests.length, 0);
  return { page, requests };
}

async function checkCompatibility(browser) {
  for (const javaScriptEnabled of [false, true]) {
    const page = await browser.newPage({ javaScriptEnabled });
    page.setDefaultTimeout(5000);
    const photos = [];
    page.on('request', req => {
      const u = new URL(req.url());
      if (u.pathname.endsWith('blue.avif')) photos.push(u);
    });
    // Give every AVIF type hint an unsupported MIME type, including preloads
    // and CSS image-set. Leave the actual URLs and response types intact.
    await page.route('**/featured', async route => {
      const response = await route.fetch({ headers: { 'accept-encoding': 'identity' } });
      const html = await response.text();
      assert.match(html, /<source type="image\/avif"/);
      await route.fulfill({ response, body: html.replaceAll('image/avif', 'image/unsupported') });
    });
    await page.goto(new URL('/featured', url).href);
    await page.locator('#tile-1').click();
    const shot = page.locator('.shot:target');
    const img = shot.locator('img');
    // The reserved image box can be visible before Firefox has pixels.
    // Poll completion because decode() can stall with scripting disabled.
    await img.waitFor();
    await page.waitForFunction(el => el.complete, await img.elementHandle());
    assert(await img.evaluate(el => el.complete && el.naturalWidth > 0));
    assert.match(await img.evaluate(el => el.currentSrc), /w=400&format=webp/);
    if (javaScriptEnabled) {
      await shot.locator('.zoom').click();
      const detail = shot.locator('.detail img');
      await detail.waitFor();
      assert.equal(await detail.evaluate(el => el.naturalWidth), 2500);
    }
    assert(photos.length && photos.every(u => u.searchParams.get('format') === 'webp'));
    await page.close();
  }
}

async function checkMouse(browser) {
  // With the strip visible, 800 pixels still cover 2x but not the wheel zoom.
  const { page, requests } = await open(browser, { width: 1100, height: 360 });
  const img = page.locator(image);
  const key = k => page.keyboard.press(k);
  const { x, y, width, height } = await img.boundingBox();
  assert.match(await img.evaluate(e => e.currentSrc), /w=800/);
  assert(await img.evaluate(el => {
    const options = { ctrlKey: true, bubbles: true, cancelable: true };
    return el.dispatchEvent(new WheelEvent('wheel', { ...options, deltaY: -200 })) &&
      el.dispatchEvent(new KeyboardEvent('keydown', { ...options, key: '+' }));
  }), 'browser zoom shortcuts must stay available');
  await page.mouse.dblclick(x + width / 2, y + height / 4);
  const enlarged = await img.boundingBox();
  assert(Math.abs(enlarged.width - 2 * width) < 1);
  assert(Math.abs(enlarged.y - (y - height / 4)) < 1, 'chosen point moved');
  await page.waitForTimeout(250);
  assert.equal(requests.length, 0, '800 pixels already cover 2x on this short screen');
  await page.mouse.down();
  await page.mouse.move(x + width / 2, y + height - 4, { steps: 5 });
  await page.mouse.up();
  assert(Math.abs((await img.boundingBox()).y - y) < 1, 'bounded pan');
  await key('ArrowDown');
  assert((await img.boundingBox()).y < y);
  await key('0');
  assert.deepEqual(await img.boundingBox(), { x, y, width, height });
  await page.mouse.move(x + width / 2, y + height / 2);
  await page.mouse.wheel(0, -550);
  await page.locator('.detail img').waitFor();
  assert.equal(requests.length, 1);
  assert.match(requests[0].search, /^\?original&v=[a-f0-9]{32}&photo=[a-f0-9]{32}$/);
  assert.equal(requests[0].href, await img.evaluate(e => e.src));
  assert.equal(await page.locator('.detail img').evaluate(e => e.naturalWidth), 3000);
  assert.equal(await page.locator('.detail img').evaluate(e => getComputedStyle(e).borderRadius), '0px');
  assert.equal(await img.evaluate(e => getComputedStyle(e).opacity), '0');
  await page.getByRole('button', { name: 'Reset photo zoom' }).click();
  await page.locator('.detail').waitFor({ state: 'detached' });
  await key('+');
  assert((await img.boundingBox()).width > width);
  await key('-');
  assert.equal(await page.locator('.magnified').count(), 0);
  await page.locator(zoom).click();
  await page.setViewportSize({ width: 1200, height: 800 });
  await page.locator('.magnified').waitFor({ state: 'detached' });
  await page.locator(zoom).click();
  await page.locator('.detail img').waitFor();
  await page.locator(first + ' .next').click();
  await page.locator('.shot:target:has(#shot-2) .close').waitFor();
  await page.locator('.magnified, .detail').first().waitFor({ state: 'detached' });
  await page.locator('.shot:target .zoom').click();
  await page.locator('.shot:target.magnified .enquire').waitFor();
  await page.locator('.shot:target .permalink').waitFor();
  await page.locator('.shot:target .close').click();
  await page.locator('#tile-2:focus').waitFor();
  await page.locator('.magnified, .detail').first().waitFor({ state: 'detached' });
  await page.close();
}

async function checkFilmstrip(browser) {
  const { page, requests } = await open(browser, { width: 1100, height: 420 }, { deviceScaleFactor: 1 });
  const img = page.locator(image);
  const strip = page.locator(first + ' .thumbnails');
  const detail = page.locator(first + ' .detail img');
  try {
    assert.match(await img.evaluate(e => e.currentSrc), /w=800/);
    await page.clock.install();
    assert.equal(await strip.getAttribute('aria-expanded'), 'true');
    await page.locator(zoom).click();
    // Let the first zoom check finish before changing only the fitted size.
    await page.clock.fastForward(250);
    const small = (await img.boundingBox()).width;
    assert(small < 800);
    assert.equal(requests.length, 0);
    await strip.click();
    const large = (await img.boundingBox()).width;
    assert(large > 800);
    await page.clock.fastForward(250);
    await detail.waitFor();
    assert.equal(await detail.evaluate(e => e.src), await img.evaluate(e => e.src));
    await strip.click();
    await detail.waitFor({ state: 'detached' });
    assert.equal((await img.boundingBox()).width, small);
    assert.equal(await img.evaluate(e => getComputedStyle(e).opacity), '1');
    await strip.click();
    await detail.waitFor();
    assert.equal((await img.boundingBox()).width, large);
    assert.equal(requests.length, 1, 'reuse the decoded detail across filmstrip toggles');
  } finally {
    await page.close();
  }
}

async function checkKeyboard(browser) {
  const { page } = await open(browser, { width: 1100, height: 320 });
  const button = page.locator(zoom);
  await page.keyboard.press('+');
  await page.keyboard.press('+');
  assert.equal(await button.getAttribute('aria-label'), 'Reset photo zoom');
  await page.keyboard.press('-');
  await page.keyboard.press('-');
  assert.equal(await button.getAttribute('aria-label'), 'Zoom in on photo');
  assert.equal(await page.locator('.magnified').count(), 0);
  // Browsers with scroll-driven controls use native arrow navigation at fit.
  if (await page.evaluate(() =>
    CSS.supports('view-timeline: --photo x') && CSS.supports('animation-timeline: --photo'))) {
    await page.keyboard.press('ArrowRight');
    await page.waitForFunction(() => Math.abs(document.querySelector('#shot-2').getBoundingClientRect().x) < 1);
  }
  await page.close();
}

async function checkLoading(browser) {
  const { page, requests } = await open(browser, { width: 390, height: 780 });
  const original = await page.locator(image).evaluate(e => e.src);
  // Navigation can cancel the first request. Hold its decoded result instead
  // so the old continuation definitely runs while the next zoom is pending.
  await page.evaluate(url => {
    const decode = HTMLImageElement.prototype.decode;
    HTMLImageElement.prototype.decode = function () {
      if (this.isConnected || this.src !== url) return decode.call(this);
      HTMLImageElement.prototype.decode = decode;
      return decode.call(this).then(() => new Promise(resolve => { window.finishFirst = resolve; }));
    };
  }, original);
  await page.locator(zoom).click();
  await page.waitForFunction(() => !!window.finishFirst);
  const status = page.locator('.shot:target .photo-loading[role=status]');
  await status.waitFor();
  assert.equal(await status.innerText(), 'Loading more detail…');
  assert.equal(await page.locator(image).evaluate(e => getComputedStyle(e).opacity), '1');
  assert.equal(await page.locator('.detail').count(), 0);
  await page.locator(first + ' .next').click();
  await page.locator('.shot:target:has(#shot-2) .close').waitFor();
  // The fragment can change before the scroll and hashchange listeners run.
  await page.locator('.magnified').waitFor({ state: 'detached' });
  assert.equal(await page.locator(first + ' .photo-loading').count(), 0);
  let fail;
  const broken = new Promise(resolve => { fail = resolve; });
  await page.route(/2\.png\?original/, async route => {
    await broken;
    await route.fulfill({ status: 200, contentType: 'image/png', body: 'invalid' });
  });
  await page.locator('.shot:target .zoom').click();
  await status.waitFor();
  await page.evaluate(() => window.finishFirst());
  assert.equal(await page.locator('.detail').count(), 0);
  assert.equal(await status.innerText(), 'Loading more detail…');
  fail();
  await status.waitFor({ state: 'detached' });
  await page.keyboard.press('0');
  await page.locator('.shot:target .zoom').click();
  await page.waitForTimeout(350);
  assert.equal(requests.length, 2, 'one attempt per photo, including decode failure');
  assert.equal(await page.locator('.detail').count(), 0, 'no stale or broken layer');
  assert.equal(await page.locator('.shot:target picture img').evaluate(e => getComputedStyle(e).opacity), '1');
  for (const n of [3, 4]) {
    await page.locator('.shot:target .next').click();
    await page.locator('.shot:target:has(#shot-' + n + ') .close').waitFor();
    await page.locator('.shot:target .zoom').click();
    await page.locator('.magnified #shot-' + n).waitFor();
    await page.waitForTimeout(300);
    assert.equal(requests.length, 2, 'large mobile or original-only photo');
  }
  await page.mouse.click(4, 300);
  await page.locator('#tile-4:focus').waitFor();
  await page.close();
}

async function checkSlowFit(browser) {
  for (const action of ['stay', 'reset', 'next', 'close']) {
    const page = await browser.newPage({ viewport: { width: 780, height: 900 } });
    page.setDefaultTimeout(5000);
    const requests = [];
    page.on('request', req => {
      if (new URL(req.url()).searchParams.has('original')) requests.push(req.url());
    });
    let release;
    const pending = new Promise(resolve => { release = resolve; });
    await page.route(/1%20blue\.png\?w=800&/, async route => {
      await pending;
      await route.continue();
    });
    try {
      await page.goto(url, { waitUntil: 'domcontentloaded' });
      await page.evaluate(() => window.addEventListener('hashchange', () => {
        window.openedShot = location.hash;
      }, { once: true }));
      await page.locator('#tile-1').click();
      await page.waitForFunction(() => window.openedShot === location.hash);
      const img = page.locator(image);
      await page.locator(zoom).waitFor();
      assert(await page.locator(zoom).isDisabled(), 'no magnifier activation before dimensions');
      // The gallery snapshot reserves the fit even before the header arrives.
      const preview = page.locator(first + ' .preview canvas');
      await preview.waitFor();
      const fit = await img.boundingBox();
      assert.deepEqual(await preview.boundingBox(), fit);
      assert.equal(fit.width, 756);
      // Fractional strip heights can leave Firefox just below 504px.
      assert(Math.abs(fit.height - 504) < 0.001, 'fit height ' + fit.height);
      await page.keyboard.press('+');
      await page.keyboard.press('+');
      await page.waitForTimeout(250);
      assert.equal(await img.evaluate(el => el.complete), false);
      assert.equal(Math.round((await img.boundingBox()).width), 1512, '2x before ' + action);
      assert.deepEqual(await preview.boundingBox(), await img.boundingBox());
      assert.equal(requests.length, 0);
      if (action === 'reset') await page.keyboard.press('0');
      if (action === 'next' || action === 'close') {
        await page.locator(first + ' .' + action).click();
        await page.locator('.magnified').waitFor({ state: 'detached' });
      }
      release();
      if (action === 'next') await page.locator('.shot:target:has(#shot-2) .prev').click();
      if (action === 'close') await page.locator('#tile-1:focus').click();
      await page.locator(zoom + ':enabled').waitFor();
      await preview.waitFor({ state: 'detached' });
      await page.waitForTimeout(300);
      assert.equal(requests.length, action === 'stay' ? 1 : 0, 'original requests after ' + action);
      if (action === 'stay') await page.locator('.detail img').waitFor();
    } finally {
      release();
      await page.close();
    }
  }
}

async function checkTouch(browser) {
  const { page, requests } = await open(browser, { width: 390, height: 780 },
    { hasTouch: true, isMobile: true });
  const session = await page.context().newCDPSession(page);
  const touch = (type, ...xs) => session.send('Input.dispatchTouchEvent', {
    type, touchPoints: xs.map((x, id) => ({ x, y: 385, id })),
  });
  const img = page.locator(image);
  const fit = await img.boundingBox();
  for (let i = 0; i < 2; i++) await page.touchscreen.tap(130, 385);
  assert(Math.abs((await img.boundingBox()).width - fit.width * 2) < 1);
  assert(Math.abs((await img.boundingBox()).x - (fit.x * 2 - 130)) < 1);
  await page.locator('.detail img').waitFor();
  // Chromium can coalesce tiny CDP movements or synthesize a dblclick.
  // Deliver each move directly to exercise only the touch recognizer.
  const strokes = (...paths) => img.evaluate((target, paths) => {
    for (const xs of paths) {
      for (const [i, clientX] of xs.entries()) {
        const point = new Touch({ identifier: 0, target, clientX, clientY: 385 });
        target.dispatchEvent(new TouchEvent(i ? 'touchmove' : 'touchstart',
          { bubbles: true, cancelable: true, touches: [point] }));
      }
      target.dispatchEvent(new TouchEvent('touchend', { bubbles: true, cancelable: true }));
    }
  }, paths);
  await strokes([130, 132], [130, 132]);
  assert.equal((await img.boundingBox()).width, fit.width, 'slight movement still allows double-tap reset');
  await page.locator(zoom).tap();
  const beforePan = await img.boundingBox();
  await strokes([130, 134, 138, 142, 146], [146]);
  assert((await img.boundingBox()).x > beforePan.x + 8, 'small steps add up to a pan, not a tap');
  assert.equal((await img.boundingBox()).width, beforePan.width);
  await touch('touchStart', 145, 245);
  for (let i = 10; i <= 70; i += 10) await touch('touchMove', 145 - i, 245 + i);
  await touch('touchEnd');
  const pinched = await img.boundingBox();
  assert(pinched.width > fit.width * 4);
  assert.equal(await page.evaluate(() => visualViewport.scale), 1);
  await touch('touchStart', 320);
  for (let x = 300; x >= 40; x -= 20) await touch('touchMove', x);
  await touch('touchEnd');
  assert((await img.boundingBox()).x < pinched.x - 200);
  assert.equal(requests.length, 1);
  await page.locator(zoom).tap();
  await touch('touchStart', 320);
  for (let x = 300; x >= 40; x -= 20) {
    await touch('touchMove', x);
    await page.waitForTimeout(25);
  }
  await page.waitForTimeout(150);
  await touch('touchMove', 39);
  await touch('touchEnd');
  await page.waitForFunction(() => Math.abs(document.querySelector('#shot-2').getBoundingClientRect().x) < 1);
  const second = page.locator('.shot:has(#shot-2)');
  await touch('touchStart', 145, 245);
  for (let i = 10; i <= 70; i += 10) await touch('touchMove', 145 - i, 245 + i);
  await touch('touchEnd');
  assert.equal(await page.evaluate(() => visualViewport.scale), 1);
  await second.locator('.detail img').waitFor();
  assert.equal(requests.length, 2);
  assert.equal(requests[1].pathname, '/images/film/2.png');
  assert.equal(await page.locator('.shot:target').getAttribute('id'), await page.locator(first).getAttribute('id'));
  // No PUBLIC_URL or sharing APIs. Even with the original loaded, offer the gallery link.
  await page.evaluate(() => {
    navigator.share = undefined;
    Object.defineProperty(navigator, 'clipboard', { value: undefined });
  });
  const prompt = page.waitForEvent('dialog');
  const tap = second.locator('.permalink').tap();
  const dialog = await prompt;
  const value = dialog.defaultValue();
  await dialog.dismiss();
  await tap;
  assert.equal(value, new URL('/film#' + await second.getAttribute('id'), url).href);
  assert.equal(await second.locator('.share-status').textContent(), '');
  await second.locator('.close').tap();
  await page.locator('#tile-2:focus').waitFor();
  await page.close();
}

(async () => {
  const failures = [];
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      for (const check of [checkCompatibility, checkFilmstrip, checkMouse, checkKeyboard, checkLoading, checkSlowFit, ...(engine === chromium ? [checkTouch] : [])]) {
        try {
          await check(browser);
        } catch (error) {
          failures.push(new Error(engine.name() + ' ' + check.name, { cause: error }));
        }
      }
    } finally {
      await browser.close();
    }
  }
  if (failures.length) throw new AggregateError(failures);
})();
