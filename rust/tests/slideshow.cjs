// Called by viewer.cjs with the synthetic gallery. Advance the browser's
// clock instead of waiting through a whole show for each assertion.
const assert = require('node:assert/strict');

// Use coordinates throughout. Moving a locator into view or moving the
// pointer after the controls disappear can reveal them and mask a hit-test bug.
async function checkIdleGestures(browser, base) {
  const page = await browser.newPage({
    viewport: { width: 320, height: 568 }, isMobile: true, hasTouch: true,
  });
  page.setDefaultTimeout(5000);
  try {
    await page.clock.install();
    await page.goto(new URL('/urban', base).href);
    await page.locator('#tile-1').tap();
    const shot = page.locator('.shot:target');
    await shot.locator('.zoom:enabled').waitFor();
    const idle = async () => {
      await shot.locator('.play').tap();
      await page.mouse.move(160, 250);
      await page.clock.fastForward(3000);
      await page.locator('.viewer.idle').waitFor();
      await page.waitForFunction(() => getComputedStyle(document.querySelector('.shot:target .next')).opacity === '0');
    };
    const magnified = () => shot.evaluate(el => el.classList.contains('magnified'));
    // Chromium hit-tests the compatibility click again after pointerdown.
    // Tap where each control used to be, without moving the mouse there.
    await page.evaluate(() => {
      navigator.share = async () => { window.shared = true; };
    });
    const tapHidden = async (selector, playing = false) => {
      const { x, y, width, height } = await shot.locator(selector).boundingBox();
      if (playing) await idle();
      else {
        await page.clock.fastForward(5000);
        await page.locator('.viewer.idle').waitFor();
      }
      const point = [x + width / 2, y + height / 2];
      const target = await page.evaluate(([x, y]) => document.elementFromPoint(x, y).className, point);
      await page.touchscreen.tap(...point);
      assert.equal(await page.evaluate(() => !!window.shared), false, selector);
      assert.equal(await page.locator('.favourite[aria-pressed=true], .magnified, [aria-label="Pause slideshow"]').count(), 0, selector);
      if (target === 'backdrop') {
        await page.locator('#tile-1:focus').waitFor();
        await page.locator('#tile-1').tap();
      } else {
        assert(['legend', 'controls'].includes(target), target);
        await page.locator('.viewer:not(.idle) .shot:target > #shot-1').waitFor();
      }
    };
    for (const selector of ['.permalink', '.favourite', '.enquire', '.zoom', '.play', '.next']) {
      await tapHidden(selector);
    }
    await tapHidden('.play', true);
    await page.clock.fastForward(7100);
    await shot.locator('#shot-1').waitFor();
    await page.touchscreen.tap(160, 250);
    await idle();
    await page.mouse.wheel(0, -120);
    await page.locator('.viewer:not(.idle)').waitFor();
    const wheel = await magnified();
    if (wheel) await shot.locator('.zoom').tap();
    await idle();
    const session = await page.context().newCDPSession(page);
    const touch = (type, ...xs) => session.send('Input.dispatchTouchEvent', {
      type, touchPoints: xs.map((x, id) => ({ x, y: 250, id })),
    });
    await touch('touchStart', 125, 195);
    for (let i = 10; i <= 60; i += 10) await touch('touchMove', 125 - i, 195 + i);
    await touch('touchEnd');
    const scale = await page.evaluate(() => visualViewport.scale);
    assert.deepEqual({ wheel, pinch: await magnified(), scale }, { wheel: true, pinch: true, scale: 1 });
    await shot.locator('.zoom').tap();
    await idle();
    await page.touchscreen.tap(5, 250);
    await page.locator('#tile-1:focus').waitFor();
  } finally {
    await page.close();
  }
}

module.exports = async function slideshow(browser, base) {
  if (browser.browserType().name() === 'chromium') await checkIdleGestures(browser, base);
  for (const mobile of [false, true]) {
    const page = await browser.newPage({
      viewport: mobile ? { width: 320, height: 568 } : { width: 1280, height: 800 },
      hasTouch: mobile, reducedMotion: mobile ? 'reduce' : 'no-preference',
    });
    page.setDefaultTimeout(5000);
    const errors = [];
    page.on('pageerror', e => errors.push(e.message));
    const key = k => page.keyboard.press(k);
    const play = page.getByRole('button', { name: 'Play slideshow' });
    const pause = page.getByRole('button', { name: 'Pause slideshow' });
    const shot = page.locator('.shot:target');
    const tick = () => page.clock.fastForward(7100);
    const wake = async () => {
      if (mobile) await page.touchscreen.tap(160, 260);
      else await page.mouse.move(20, 150);
      await page.locator('.viewer:not(.idle)').waitFor();
    };
    try {
      await page.clock.install();
      if (mobile) await page.addInitScript(() => {
        Object.defineProperty(document, 'fullscreenEnabled', { value: false });
      });
      await page.goto(new URL('/urban', base).href);
      const last = page.locator('.frame').last();
      await last.focus();
      await key('Enter');
      await shot.locator('.zoom:enabled').waitFor();
      await shot.locator('.filmstrip [aria-current]').waitFor();
      await page.locator('.shot:target:focus').waitFor();
      const start = page.url();
      await tick();
      assert.equal(page.url(), start);
      await page.locator('.viewer.idle').waitFor();
      assert.equal(await play.count(), 1);
      await wake();
      const box = await play.boundingBox();
      assert.equal(Math.round(box.width), 44);
      assert.equal(Math.round(box.height), 44);
      assert(await play.evaluate(e => {
        const r = e.getBoundingClientRect();
        return r.left >= 0 && r.bottom <= innerHeight && r.right <= innerWidth &&
          e.contains(document.elementFromPoint(r.left + 22, r.top + 22));
      }));
      if (mobile) {
        assert.equal(await page.locator('.fullscreen').count(), 0);
        await play.tap();
      } else {
        await play.focus();
        await key('Space');
      }
      await pause.waitFor();
      await page.clock.fastForward(3000);
      await page.locator('.viewer.idle').waitFor();
      assert.equal(page.url(), start);
      if (mobile) assert.equal(await shot.locator('.close').evaluate(e =>
        getComputedStyle(e).transitionDuration), '0s');
      await page.clock.fastForward(4100);
      await page.locator('#shot-1').locator('..').locator('.play[aria-label="Pause slideshow"]').waitFor();
      await tick();
      await page.locator('.shot:target > #shot-2').waitFor();
      const second = await page.locator('#tile-2').getAttribute('href');
      assert.equal(new URL(page.url()).hash, second);
      assert.equal(await shot.locator('.filmstrip [aria-current]').getAttribute('href'), second);
      if (mobile) {
        await page.touchscreen.tap(160, 260);
      } else {
        await page.locator('.shot:target .play:focus').waitFor();
        await key('Enter');
      }
      await play.waitFor();
      assert.equal(await shot.locator('.enquire').getAttribute('href'), '/contact?photo=urban.' + second.slice(1));
      assert.equal(new URL(await shot.locator('.permalink').getAttribute('href'), base).hash, second);
      await page.evaluate(() => { navigator.share = async ({ url }) => { window.shared = url; }; });
      await shot.locator('.permalink').click();
      assert.equal(await page.evaluate(() => window.shared), await shot.locator('.permalink').evaluate(a => a.href));
      await shot.locator('.favourite').click();
      assert.equal(await shot.locator('.favourite[aria-pressed=true]').getAttribute('data-key'), 'urban.' + second.slice(1));
      await tick();
      assert.equal(new URL(page.url()).hash, second);

      await wake();
      if (mobile) {
        await play.tap();
      } else {
        await play.click();
        await page.clock.fastForward(3000);
        await wake();
      }
      await pause.waitFor();
      await key('+');
      await page.locator('.shot:target.magnified').waitFor();
      await play.click();
      assert.equal(await page.locator('.magnified').count(), 0);
      await page.evaluate(() => {
        Object.defineProperty(document, 'hidden', { value: true, configurable: true });
        document.dispatchEvent(new Event('visibilitychange'));
        delete document.hidden;
        document.dispatchEvent(new Event('visibilitychange'));
      });
      await play.waitFor();
      await tick();
      assert.equal(new URL(page.url()).hash, second);

      await wake();
      const full = shot.locator('.fullscreen');
      if (await full.count()) {
        await full.click();
        await page.waitForFunction(() => {
          const control = document.querySelector('.shot:target .fullscreen');
          return control.hidden || control.title === 'Exit fullscreen';
        });
        if (await full.isVisible()) {
          const radius = () => shot.locator('picture img').evaluate(img => getComputedStyle(img).borderRadius);
          assert.equal(await full.getAttribute('aria-label'), 'Exit fullscreen');
          assert.equal(await radius(), '0px');
          await full.click();
          await shot.locator('.fullscreen[aria-label="Enter fullscreen"]').waitFor();
          assert.equal(await radius(), '8px');
          await full.click();
          await shot.locator('.fullscreen[aria-label="Exit fullscreen"]').waitFor();
        }
      }
      await play.click();
      await page.clock.fastForward(3000);
      if (mobile) await page.touchscreen.tap(5, 180);
      else await page.mouse.click(5, 180);
      await page.locator('#tile-2:focus').waitFor();
      await page.waitForFunction(() => !document.fullscreenElement);
      await key('Enter');
      await play.waitFor();
      await tick();
      assert.equal(new URL(page.url()).hash, second);
      assert.deepEqual(errors, []);
    } catch (error) {
      throw new Error(browser.browserType().name() + ' slideshow ' + (mobile ? 'mobile' : 'desktop'), { cause: error });
    } finally {
      await page.close();
    }
  }
};
