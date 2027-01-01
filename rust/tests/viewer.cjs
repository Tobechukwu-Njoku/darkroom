// Run against the default Rust site with Playwright and its browsers installed:
// node rust/tests/viewer.cjs http://127.0.0.1:8080
// With the synthetic EXIF gallery, run from rust/ instead:
// cargo test --locked --test metadata viewer_exif_browsers -- --ignored
// Exercise the fallback with scripting disabled as well as normal pages.
const assert = require('node:assert/strict');
const favourites = require('./favourites.cjs');
const position = require('./position.cjs');
const slideshow = require('./slideshow.cjs');
const { chromium, firefox, webkit } = require('playwright');
const shot = n => '.shot:has(> #shot-' + n + ')';
const previews = process.argv.includes('--previews');
const permalink = hash => (previews ? '/photo/urban.' + hash.slice(1) : '/urban') + hash;

// Measure ink inside the rim. A centred line box can still leave a glyph low.
async function checkIcon(page, selector, direction = 0) {
  const link = page.locator(selector);
  const { width, height } = await link.boundingBox();
  assert(Math.abs(width - 44) < 0.01 && Math.abs(height - 44) < 0.01,
    selector + ' size ' + [width, height]);
  const png = await link.screenshot({ scale: 'css' });
  const icon = await page.evaluateHandle(data => {
    const image = new Image();
    image.src = 'data:image/png;base64,' + data;
    return image;
  }, png.toString('base64'));
  // Firefox with scripting disabled loads images but never resolves decode().
  await page.waitForFunction(image => image.complete, icon);
  const [dx, dy, tip] = await icon.evaluate(image => {
    const ctx = document.createElement('canvas').getContext('2d');
    ctx.drawImage(image, 0, 0);
    const pixels = ctx.getImageData(8, 8, 28, 28).data;
    const xs = [], ys = [];
    for (let i = 0; i < pixels.length; i += 4) {
      if (pixels[i] > 128) {
        xs.push(i / 4 % 28);
        ys.push(Math.floor(i / 4 / 28));
      }
    }
    const centre = a => 8 + (Math.min(...a) + Math.max(...a) + 1) / 2;
    const middle = xs.filter((_, i) => Math.abs(ys[i] - 13.5) <= 1);
    return [centre(xs) - image.width / 2, centre(ys) - image.height / 2,
      centre(middle) - image.width / 2];
  });
  await icon.dispose();
  assert(Math.abs(dx) <= 1 && Math.abs(dy) <= 1, selector + ' offset ' + [dx, dy]);
  if (direction) assert(tip * direction > 2, selector + ' tip offset ' + tip);
}

// Start on Previous and follow the normal controls through the scrollable text.
async function checkLegendKeyboard(page, shot, javaScriptEnabled) {
  if (javaScriptEnabled) {
    await shot.locator('.zoom:enabled').waitFor();
    await page.keyboard.press('Tab');
    await shot.locator('.zoom:focus').waitFor();
  }
  await page.keyboard.press('Tab');
  const paragraph = shot.locator('.legend p:focus-visible');
  await paragraph.waitFor();
  assert(await paragraph.evaluate(p =>
    getComputedStyle(p).outlineStyle !== 'none' && p.scrollHeight > p.clientHeight && p.scrollTop === 0));
  await page.keyboard.press('End');
  // Poll from the driver so the check also works with page scripting disabled.
  const atEnd = () => paragraph.evaluate(p => p.scrollTop + p.clientHeight >= p.scrollHeight - 1);
  for (let i = 0; i < 40 && !await atEnd(); i++) await page.waitForTimeout(50);
  assert(await atEnd(), JSON.stringify(await paragraph.evaluate(p =>
    [p.scrollTop, p.clientHeight, p.scrollHeight])));
  await page.keyboard.press('Tab');
  await shot.locator(javaScriptEnabled ? '.play:focus' : '.next:focus').waitFor();
}

async function checkExif(browser, javaScriptEnabled) {
  for (const [width, height] of [[320, 568], [568, 280]]) {
    const page = await browser.newPage({
      viewport: { width, height }, javaScriptEnabled, hasTouch: true,
    });
    page.setDefaultTimeout(5000);
    try {
      await page.goto(new URL('/film', process.argv[2]).href);
      await page.locator('#tile-1').tap();
      const shot = page.locator('.shot').first();
      const second = page.locator('.shot').nth(1);
      await shot.locator('.exif').waitFor();
      if (javaScriptEnabled) await shot.locator('.filmstrip [aria-current]').waitFor();
      else assert.equal(await page.locator('.filmstrip').count(), 0);
      assert.match(await shot.locator('.legend').textContent(), /Evening light.*Last light over the harbour.*ISO 400/);
      const geometry = await shot.evaluate(el => {
        const img = el.querySelector('img');
        const box = img.getBoundingClientRect();
        const picture = img.parentElement.getBoundingClientRect();
        const controls = el.querySelector('.controls').getBoundingClientRect();
        const p = el.querySelector('.legend p');
        return {
          dx: (box.left + box.right - innerWidth) / 2,
          dy: (box.top + box.bottom - picture.top - picture.bottom) / 2,
          fits: box.height > 80 && box.bottom <= controls.top + 1 && controls.bottom <= innerHeight &&
            Math.abs(box.height - box.width * img.naturalHeight / img.naturalWidth) < 2 &&
            el.scrollWidth <= innerWidth && p.scrollWidth <= p.clientWidth,
        };
      });
      assert(geometry.fits && Math.abs(geometry.dx) <= 1 && Math.abs(geometry.dy) <= 1,
        JSON.stringify(geometry));
      await shot.locator('picture img').tap();
      assert.equal(await shot.locator('.zoom').count(), Number(javaScriptEnabled));
      assert.equal(await shot.locator('.thumbnails').count(), Number(javaScriptEnabled));
      assert.equal(await shot.locator('.exhibit').count(), Number(javaScriptEnabled));
      if (javaScriptEnabled) {
        await shot.locator('.exhibit').tap();
        await shot.locator('.exhibition-controls').waitFor();
        assert.equal(await shot.locator('.legend p').isVisible(), false);
        await shot.locator('.end-exhibition').tap();
        await page.waitForFunction(() => !document.fullscreenElement);
        await shot.locator('.legend p').waitFor();
        const strip = await shot.locator('.filmstrip').boundingBox();
        const caption = await shot.locator('.legend p').boundingBox();
        const photo = await shot.locator('picture img').boundingBox();
        assert(photo.height > 0 && photo.y + photo.height <= caption.y &&
          caption.y + caption.height <= strip.y && strip.y + strip.height <= height);
        await shot.locator('.thumbnails').tap();
        await shot.locator('.zoom').tap();
        await shot.locator('.zoom[aria-label="Reset photo zoom"]').waitFor();
        await shot.locator('.zoom').tap();
      }
      await shot.locator('.next').tap();
      await second.locator('.close').waitFor();
      assert.equal(await second.locator('.exif').count(), 0);
      assert.equal(await second.locator('.legend p').textContent(), 'Morning mist over '.repeat(10).trim());
      await second.locator('.prev').focus();
      await checkLegendKeyboard(page, second, javaScriptEnabled);
      await second.locator('.prev').focus();
      await page.keyboard.press('Enter');
      await shot.locator('.close').waitFor();
      await page.keyboard.press('Tab');
      await shot.locator('.close:focus').waitFor();
      await page.keyboard.press('Tab');
      await shot.locator('.prev:focus').waitFor();
      await checkLegendKeyboard(page, shot, javaScriptEnabled);
      await page.touchscreen.tap(5, Math.floor(height / 2));
      await page.locator('#tile-1:focus').waitFor();
    } catch (error) {
      throw new Error(browser.browserType().name() + ' EXIF at ' + width + ' JS ' + javaScriptEnabled, { cause: error });
    } finally {
      await page.close();
    }
  }
}

// Landscape 3 uses a 3:2 SVG in a 2000:1100 gallery slot. The tap is
// inside the wider slot but just outside the painted SVG in the viewer.
async function checkLetterbox(browser) {
  const page = await browser.newPage({
    viewport: { width: 844, height: 390 }, isMobile: true, hasTouch: true,
  });
  try {
    await page.goto(new URL('/landscape', process.argv[2]).href);
    // The same suite also runs against sites with real photos.
    if (!await page.locator(shot(3) + ' img[src^="/assets/tile-"]').count()) return;
    await page.locator('#tile-2').tap();
    await page.locator(shot(2) + ' .next').tap();
    await page.locator(shot(3) + ' .close').waitFor();
    await page.locator(shot(3) + ' picture img').tap();
    assert(await page.locator(shot(3) + ':target').isVisible());
    await page.touchscreen.tap(206, 194);
    await page.locator('#tile-3:focus').waitFor({ timeout: 5000 });
    assert.equal(await page.locator('.viewer:visible').count(), 0);
  } finally {
    await page.close();
  }
}

// A swipe changes the visible controls without changing :target. Activate
// the link on that slide and then follow the copied URL in a fresh document.
async function checkSwipe(browser, action) {
  const page = await browser.newPage({
    viewport: { width: 320, height: 568 }, isMobile: true, hasTouch: true, javaScriptEnabled: ['share', 'favourite', 'slideshow'].includes(action),
  });
  page.setDefaultTimeout(5000);
  try {
    if (action === 'slideshow') await page.clock.install();
    await page.goto(new URL('/urban', process.argv[2]).href);
    await page.locator('#tile-1').tap();
    await page.locator(shot(1) + ' .close').waitFor();
    if (action === 'share') await page.locator(shot(1) + ' .filmstrip [aria-current]').waitFor();
    if (action === 'slideshow') {
      await page.locator(shot(1) + ' .play').tap();
      await page.clock.fastForward(3000);
      await page.locator('.viewer.idle').waitFor();
    }
    const start = page.url();
    const session = await page.context().newCDPSession(page);
    const touch = (type, x) => session.send('Input.dispatchTouchEvent', {
      type, touchPoints: x ? [{ x, y: 230 }] : [],
    });
    await touch('touchStart', 280);
    for (let x = 260; x >= 40; x -= 20) {
      await touch('touchMove', x);
      await page.waitForTimeout(25);
    }
    await page.waitForTimeout(150);
    await touch('touchMove', 39);
    await touch('touchEnd');
    // Wait for the snap to finish before hitting the link. A locator tap
    // could scroll the viewer to the expected slide on its own.
    const snapped = () => page.evaluate(() => {
      const slide = document.getElementById('shot-2').parentElement;
      return Math.abs(slide.getBoundingClientRect().x) < 1 &&
        document.elementFromPoint(40, 32) === slide.querySelector('.permalink');
    });
    for (let i = 0; i < 100 && !await snapped(); i++) await page.waitForTimeout(30);
    assert(await snapped(), 'Swipe did not reveal the second photo link');
    assert.equal(page.url(), start);
    if (action === 'slideshow') {
      assert.equal(await page.locator('[aria-label="Pause slideshow"]').count(), 0);
      await page.locator(shot(2) + ' .play').tap();
      await page.clock.fastForward(7100);
      await page.locator(shot(3) + ':target .close').waitFor();
      await page.touchscreen.tap(5, 235);
      await page.locator('#tile-3:focus').waitFor();
      return;
    }
    const expected = new URL(await page.locator('#tile-2').getAttribute('href'), start).href;
    if (action === 'favourite') {
      const heart = page.locator(shot(2) + ' .favourite');
      const box = await heart.boundingBox();
      const enquire = await page.locator(shot(2) + ' .enquire').boundingBox();
      const close = await page.locator(shot(2) + ' .close').boundingBox();
      assert(box.width === 44 && box.height === 44 && box.x > enquire.x + enquire.width && box.x + 44 < close.x);
      const zoom = page.locator(shot(2) + ' .zoom');
      await zoom.tap();
      await page.locator(shot(2) + '.magnified').waitFor();
      await page.touchscreen.tap(box.x + 22, box.y + 22);
      assert.equal(await heart.getAttribute('aria-pressed'), 'true');
      assert.equal(await page.locator(shot(1) + ' .favourite').getAttribute('aria-pressed'), 'false');
      await zoom.tap();
      await page.locator(shot(2) + ' .close').tap();
      await page.locator('#tile-2:focus').waitFor();
      await page.goto(new URL('/about', start).href);
      await page.goto(new URL('/urban', start).href);
      assert.equal(await page.locator('.resume').getAttribute('href'), new URL(expected).hash);
      await page.locator('#show-favourites').tap();
      assert.equal(await page.locator('#favourites li a').getAttribute('href'), '/urban' + new URL(expected).hash);
      return;
    }
    if (action === 'enquire') {
      const box = await page.locator(shot(2) + ' .enquire').boundingBox();
      const close = await page.locator(shot(2) + ' .close').boundingBox();
      assert(box.x > 0 && box.width >= 44 && box.height === 44 && box.x + box.width < close.x);
      await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
      await checkEnquiry(page, expected);
      return;
    }
    const shared = new URL(permalink(new URL(expected).hash), start).href;
    if (action === 'share') {
      const current = page.locator(shot(2) + ' .filmstrip [aria-current]');
      assert.equal(await current.getAttribute('href'), new URL(expected).hash);
      await page.evaluate(() => {
        navigator.share = async data => { window.shared = data; };
      });
      await page.touchscreen.tap(40, 32);
      await page.waitForFunction(() => window.shared);
      assert.deepEqual(await page.evaluate(() => window.shared), { url: shared });
      assert.equal(page.url(), start);
      return;
    }
    await page.touchscreen.tap(40, 32);
    await page.waitForURL(shared);
    assert.equal(page.url(), shared);
    await page.goto('about:blank');
    await page.goto(shared);
    await page.locator(shot(2) + ':target .close').tap();
    await page.locator('#tile-2:focus').waitFor();
  } finally {
    await page.close();
  }
}

async function checkImmersive(browser) {
  const page = await browser.newPage({
    viewport: { width: 320, height: 568 }, hasTouch: true, reducedMotion: 'reduce',
  });
  page.setDefaultTimeout(5000);
  try {
    await page.clock.install();
    await page.goto(new URL('/film#shot-1', process.argv[2]).href);
    const first = page.locator(shot(1));
    await first.locator('.zoom:enabled').waitFor();
    await first.locator('.filmstrip [aria-current]').waitFor();
    const image = first.locator('picture img');
    const fit = await image.boundingBox();
    const opacity = selector => first.locator(selector).evaluate(el => getComputedStyle(el).opacity);
    const idle = async () => {
      await page.clock.fastForward(5000);
      await page.locator('.viewer.idle').waitFor();
      assert.equal(await opacity('.photo-actions'), '0');
      assert.equal(await opacity('.zoom'), '0');
      assert.equal(await opacity('.filmstrip'), '0');
    };
    await idle();
    assert.equal(await opacity('.legend p'), '0');
    assert.deepEqual(await image.boundingBox(), fit);
    assert.equal(await first.getByRole('link', { name: 'Share', exact: true }).count(), 1);
    // Use the original coordinates so locator scrolling cannot wake the viewer.
    const tap = () => page.touchscreen.tap(fit.x + fit.width / 2, fit.y + fit.height / 2);
    await tap();
    assert.equal(await opacity('.legend p'), '1');
    assert.equal(await opacity('.filmstrip'), '1');
    assert.equal(await opacity('.photo-actions'), '1');
    assert.deepEqual(await image.boundingBox(), fit);
    assert.equal(new URL(page.url()).hash, '#shot-1');
    await first.locator('.zoom').tap();
    await idle();
    await tap();
    assert.equal(await first.locator('.zoom').getAttribute('aria-label'), 'Reset photo zoom');
    await idle();
    await page.keyboard.press('0');
    assert.deepEqual(await image.boundingBox(), fit);
    assert.equal(await opacity('.zoom'), '1');
    await idle();
    await first.locator('.shot-alias').focus();
    await page.keyboard.press('Tab');
    await first.locator('.close:focus-visible').waitFor();
    await page.clock.fastForward(5000);
    assert.equal(await opacity('.photo-actions'), '1');
    await page.keyboard.press('Enter');
    await page.locator('#tile-1:focus').waitFor();
    await page.keyboard.press('Enter');
    await first.locator('.close').waitFor();
    assert.equal(await opacity('.zoom'), '1');
    await idle();
    await page.touchscreen.tap(5, 250);
    await page.locator('#tile-1:focus').waitFor();
  } catch (error) {
    throw new Error(browser.browserType().name() + ' immersive viewer', { cause: error });
  } finally {
    await page.close();
  }
}

async function checkShare(browser) {
  const page = await browser.newPage({ viewport: { width: 320, height: 568 } });
  page.setDefaultTimeout(5000);
  try {
    await page.clock.install();
    const gallery = new URL('/urban', process.argv[2]);
    gallery.username = 'viewer';
    gallery.password = require('node:crypto').randomUUID();
    await page.goto(gallery.href);
    const fragment = await page.locator('#tile-1').getAttribute('href');
    gallery.hash = fragment;
    await page.goto(gallery.href);
    const start = await page.evaluate(() => location.href);
    const url = new URL(permalink(fragment), gallery.origin).href;
    const link = page.locator('.shot:target').getByRole('link', { name: 'Share', exact: true });
    assert(await link.evaluate(a => !!a.username && !!a.password));
    const notice = page.locator('.shot:target .share-status[role=status]');
    await page.evaluate(() => {
      window.calls = [];
      navigator.share = async data => {
        calls.push(data);
        throw new DOMException('Cancelled', 'AbortError');
      };
      Object.defineProperty(navigator, 'clipboard', {
        configurable: true, value: { writeText: async text => calls.push(text) },
      });
      window.prompt = (_, text) => calls.push(['manual', text]);
    });
    await link.press('Enter');
    assert.deepEqual(await page.evaluate(() => calls), [{ url }]);
    assert.equal(await notice.textContent(), '');
    await page.evaluate(() => {
      navigator.share = undefined;
      navigator.clipboard.writeText = text => new Promise(resolve => {
        calls.push(text);
        window.finishCopy = resolve;
      });
    });
    await link.click();
    await page.clock.fastForward(5000);
    await page.evaluate(() => window.finishCopy());
    assert.equal(await notice.textContent(), 'Link copied');
    assert.equal(await notice.evaluate(el => getComputedStyle(el.parentElement).opacity), '1');
    assert.equal(await page.evaluate(() => calls.at(-1)), url);
    await page.clock.fastForward(2500);
    assert.equal(await notice.textContent(), '');
    await page.evaluate(() => {
      navigator.share = async () => { throw new DOMException('Denied', 'NotAllowedError'); };
      navigator.clipboard.writeText = async () => { throw new DOMException('Denied', 'NotAllowedError'); };
    });
    await link.click();
    assert.equal(await notice.textContent(), '');
    await page.evaluate(() => {
      navigator.share = undefined;
      Object.defineProperty(navigator, 'clipboard', { value: undefined });
    });
    await link.click();
    assert.equal(await notice.textContent(), '');
    assert.deepEqual(await page.evaluate(() => calls.slice(2)), [['manual', url], ['manual', url]]);
    assert.equal(await link.evaluate(a => {
      const click = new MouseEvent('click', { bubbles: true, cancelable: true, ctrlKey: true });
      let prevented;
      document.addEventListener('click', e => {
        prevented = e.defaultPrevented;
        e.preventDefault();
      }, { once: true });
      a.dispatchEvent(click);
      return prevented;
    }), false);
    assert.equal(await page.evaluate(() => location.href), start);
  } finally {
    await page.close();
  }
}

// Messaging apps may drop the fragment. The autofocus slide still owns
// the heart and the enquiry, and the saved link uses the stable gallery URL.
async function checkShared(browser) {
  const page = await browser.newPage({ viewport: { width: 320, height: 568 }, hasTouch: true });
  page.setDefaultTimeout(5000);
  try {
    const gallery = new URL('/urban', process.argv[2]);
    await page.goto(gallery.href);
    const fragment = await page.locator('#tile-5').getAttribute('href');
    const shared = new URL(permalink(fragment), gallery);
    await page.goto(shared.origin + shared.pathname);
    const slide = page.locator(shot(5) + '[autofocus]');
    const current = slide.locator('.filmstrip [aria-current]');
    assert.equal(await current.getAttribute('href'), fragment);
    await slide.and(page.locator(':focus')).waitFor();
    await slide.locator('.show-grid').tap();
    await slide.locator('.photo-grid [aria-current]:focus').waitFor();
    await page.keyboard.press('Escape');
    await slide.locator('.show-grid:focus').waitFor();
    assert.equal(new URL(page.url()).hash, '');
    await slide.locator('.zoom:enabled').tap();
    await page.locator(shot(5) + '.magnified').waitFor();
    await slide.locator('.favourite').tap();
    assert.equal(await slide.locator('.favourite').getAttribute('aria-pressed'), 'true');
    assert.equal(await slide.locator('.permalink').getAttribute('href'), permalink(fragment));
    await slide.locator('.close').tap();
    await page.locator('#show-favourites').tap();
    assert.equal(await page.locator('#favourites li a').getAttribute('href'), '/urban' + fragment);
    await page.goto('about:blank');
    await page.goto(shared.href);
    assert.equal(await current.getAttribute('href'), fragment);
    await slide.and(page.locator(':focus')).waitFor();
    await slide.locator('.favourite[aria-pressed=true]').waitFor();
    await slide.locator('.enquire').tap();
    await checkEnquiry(page, gallery.href + fragment);
  } finally {
    await page.close();
  }
}

async function checkEnquiry(page, expected) {
  const url = new URL(expected);
  const key = url.pathname.slice(1) + '.' + url.hash.slice(1);
  await page.waitForURL(new URL('/contact?photo=' + key, url).href);
  const photo = page.locator('form .enquiry');
  assert.equal(await photo.getAttribute('href'), url.pathname + url.hash);
  assert.equal(await page.locator('input[name="photo"]').inputValue(), key);
  assert(await photo.locator('img').evaluate(img => img.naturalWidth > 0));
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  // Spaces pass native required validation and fail server-side trimming.
  await page.locator('input[name="name"]').fill('   ');
  await page.locator('input[name="email"]').fill('visitor@example.org');
  await page.locator('textarea').fill('Is this available as a print?');
  await page.locator('button[type="submit"]').click();
  await page.locator('#name-error').waitFor();
  assert.equal(await page.locator('textarea').inputValue(), 'Is this available as a print?');
  assert.equal(await page.locator('input[name="photo"]').inputValue(), key);
  await photo.click();
  await page.waitForURL(expected);
  await page.locator('.shot:target .close').waitFor();
}

async function checkNavigation(browser) {
  const page = await browser.newPage({ viewport: { width: 390, height: 800 }, hasTouch: true });
  page.setDefaultTimeout(5000);
  try {
    const native = await page.evaluate(() =>
      CSS.supports('view-timeline: --photo x') && CSS.supports('animation-timeline: --photo'));
    for (const direction of [1, -1]) {
      await page.emulateMedia({ reducedMotion: direction < 0 ? 'reduce' : 'no-preference' });
      for (const input of native ? ['key', 'wheel'] : ['key', 'wheel', 'touch']) {
        await page.goto(new URL('/urban', process.argv[2]).href);
        const last = await page.locator('.shot').count();
        const from = native ? 5 : direction > 0 ? last : 1;
        const to = native ? from + direction : direction > 0 ? 1 : last;
        await page.locator('#tile-' + from).focus();
        await page.keyboard.press('Enter');
        const current = page.locator(shot(from));
        await current.locator('.filmstrip [aria-current]').waitFor();
        if (input === 'key') {
          await page.keyboard.press(direction > 0 ? 'ArrowRight' : 'ArrowLeft');
        } else if (input === 'wheel') {
          await page.mouse.move(195, 350);
          await page.mouse.wheel(direction * 320, 0);
        } else {
          // Synthetic touch exercises the fallback handler only. Native
          // scrolling requires trusted events (see checkSwipe).
          await current.locator('picture img').evaluate((img, direction) => {
            for (const type of ['touchstart', 'touchmove', 'touchend']) {
              const clientX = 195 + (type === 'touchstart' ? 120 : -120) * direction;
              const changedTouches = [{ clientX, clientY: 350 }];
              img.dispatchEvent(Object.assign(new Event(type, { bubbles: true, cancelable: true }),
                { changedTouches, touches: type === 'touchend' ? [] : changedTouches }));
            }
          }, direction);
        }
        const next = page.locator(shot(to));
        await next.locator('.filmstrip [aria-current]').waitFor();
        await next.locator('.close').waitFor();
        await page.keyboard.press('Tab');
        await next.locator('.close:focus').waitFor();
        await page.keyboard.press('Enter');
        await page.locator('#tile-' + to + ':focus').waitFor();
        if (!native && input === 'key') {
          await page.goBack();
          await next.locator('.filmstrip [aria-current]').waitFor();
          await page.goBack();
          await current.locator('.filmstrip [aria-current]').waitFor();
          await current.locator('.close').waitFor();
        }
      }
    }
  } finally {
    await page.close();
  }
}

async function check(page, width) {
  const key = k => page.keyboard.press(k);
  const focused = selector => page.locator(selector + ':focus').waitFor();
  const firstTile = async () => {
    await page.locator('.skip').focus();
    await key('Enter');
    await key('Tab');
    await focused('#tile-1');
  };
  const open = async n => {
    await page.locator('#tile-' + n).focus();
    await key('Enter');
    await focused(shot(n));
    await visible(n);
  };
  const visible = async n => {
    // Wait for native scroll snap, then check the actual hit target.
    const close = page.locator(shot(n) + ' .close');
    await close.waitFor();
    for (let i = 0; i < 100; i++) {
      const snapped = await close.evaluate(e => {
        const r = e.getBoundingClientRect();
        return Math.abs(e.parentElement.getBoundingClientRect().x) < 1 &&
          document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === e;
      });
      if (snapped) {
        assert.equal(await page.locator('.shot .close:visible').count(), 1);
        const fragment = await page.locator('#tile-' + n).getAttribute('href');
        assert.match(fragment, /^#photo-[a-f0-9]{32}(-\d+)?$/);
        const link = page.locator('.permalink:visible');
        assert.equal(await link.getAttribute('href'), permalink(fragment));
        const { x, y, width, height } = await link.boundingBox();
        const enquiry = page.locator('.enquire:visible');
        const box = await enquiry.boundingBox();
        assert(x >= 0 && y >= 0 && height === 44 && x + width < box.x);
        assert(box.y === y && box.height === 44 && box.x + box.width < (await close.boundingBox()).x);
        assert.equal(await enquiry.getAttribute('href'), '/contact?photo=urban.' + fragment.slice(1));
        return;
      }
      await page.waitForTimeout(30);
    }
    assert.fail('Viewer did not settle on an unobstructed shot ' + n);
  };
  const close = async n => {
    await key('Tab');
    await focused(shot(n) + ' .close');
    await key('Enter');
    await focused('#tile-' + n);
    assert.equal(await page.locator(':popover-open, .viewer:visible').count(), 0);
  };
  const navigate = async (from, direction, to) => {
    for (let i = 0; i < (direction === 'prev' ? 2 : 3); i++) await key('Tab');
    await focused(shot(from) + ' .' + direction);
    await key('Enter');
    await focused(shot(to));
    await visible(to);
  };

  await page.goto(new URL('/urban', process.argv[2]).href);
  assert.equal(await page.locator('#show-favourites:visible, .favourite:visible').count(), 0);
  assert.equal(await page.locator('.zoom').count(), 0);
  assert.equal(await page.locator('.play, .fullscreen, .exhibit').count(), 0);
  if (width === 1440) {
    for (const panel of ['about', 'contact']) {
      const trigger = 'nav [popovertarget="panel-' + panel + '"]';
      await page.locator(trigger).focus();
      await key('Enter');
      await focused('#panel-' + panel + ' .close');
      await checkIcon(page, '#panel-' + panel + ' .close');
      for (let i = 0; i < 5; i++) {
        await key('Tab');
        assert.equal(await page.locator('.frame:focus').count(), 0);
      }
      await key('Escape');
      await page.locator(':popover-open').waitFor({ state: 'detached' });
      await firstTile();
      await key('Enter');
      await visible(1);
      await close(1);
    }
  } else {
    await checkIcon(page, 'button.menu');
    await page.locator('button.menu').click();
    await checkIcon(page, '#menu .close');
    await page.locator('#menu .close').click();
  }

  const count = await page.locator('.frame').count();
  await firstTile();
  for (let n = 2; n <= count; n++) {
    await key('Tab');
    await focused('#tile-' + n);
  }
  await open(count);
  await navigate(count, 'next', 1);
  await checkIcon(page, shot(1) + ' .close');
  await checkIcon(page, shot(1) + ' .prev', -1);
  await checkIcon(page, shot(1) + ' .next', 1);
  await navigate(1, 'prev', count);
  await close(count);

  const timelines = await page.evaluate(() =>
    CSS.supports('view-timeline: --photo x') && CSS.supports('animation-timeline: --photo'));
  for (const delta of [1, -1]) {
    await open(5);
    const scroll = await page.locator('.viewer').evaluate(e => getComputedStyle(e).overflowX);
    assert.equal(scroll, timelines ? 'auto' : 'hidden');
    await key(delta > 0 ? 'ArrowRight' : 'ArrowLeft');
    if (timelines) {
      await visible(5 + delta);
    } else {
      await visible(5);
      await navigate(5, delta > 0 ? 'next' : 'prev', 5 + delta);
    }
    await close(5 + delta);
  }

  const fragment = await page.locator('#tile-5').getAttribute('href');
  if (previews) {
    const link = new URL(permalink(fragment), process.argv[2]);
    for (const direct of [link.href, link.origin + link.pathname]) {
      await page.goto('about:blank');
      await page.goto(direct);
      await visible(5);
      await focused(shot(5));
      assert.match(await page.locator('meta[property="og:image"]').getAttribute('content'),
        /\/images\/urban\/5\.jpg\?photo=/);
      await navigate(5, 'next', 6);
      await page.locator('.permalink:visible').focus();
      await key('Enter');
      await focused(shot(6));
      await visible(6);
      assert.match(await page.locator('meta[property="og:image"]').getAttribute('content'),
        /\/images\/urban\/6\.jpg\?photo=/);
      await close(6);
    }
  }
  for (const hash of [fragment, '#shot-5']) {
    await page.goto('about:blank');
    await page.goto(new URL('/urban' + hash, process.argv[2]).href);
    await visible(5);
    await close(5);
  }
  await page.goto(new URL('/urban#photo-' + '0'.repeat(32), process.argv[2]).href);
  assert.equal(await page.locator('.viewer:visible').count(), 0);
  assert(await page.locator('#tile-1').isVisible());

  await open(5);
  for (const control of ['close', 'prev', 'next', 'permalink', 'enquire']) {
    await key('Tab');
    await focused(shot(5) + ' .' + control);
  }
  const expected = page.url();
  await key('Enter');
  await checkEnquiry(page, expected);
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      if (engine === chromium) {
        await checkSwipe(browser, 'link');
        await checkSwipe(browser, 'share');
        await checkSwipe(browser, 'enquire');
        await checkSwipe(browser, 'favourite');
        await checkSwipe(browser, 'slideshow');
      }
      await checkNavigation(browser);
      await checkShare(browser);
      await slideshow(browser, process.argv[2]);
      await favourites(browser, process.argv[2], process.argv.includes('--exif'), checkIcon);
      if (previews) {
        await checkShared(browser);
        await position(browser, process.argv[2]);
      }
      if (engine !== firefox) await checkLetterbox(browser);
      for (const width of [390, 1440]) {
        const page = await browser.newPage({
          viewport: { width, height: 900 }, javaScriptEnabled: false,
          reducedMotion: width === 390 ? 'reduce' : 'no-preference',
        });
        page.setDefaultTimeout(5000);
        try {
          await check(page, width);
        } catch (error) {
          throw new Error(engine.name() + ' at ' + width, { cause: error });
        }
        await page.close();
      }
      if (process.argv.includes('--exif')) {
        await checkImmersive(browser);
        for (const enabled of [false, true]) await checkExif(browser, enabled);
      }
    } finally {
      await browser.close();
    }
  }
})();
