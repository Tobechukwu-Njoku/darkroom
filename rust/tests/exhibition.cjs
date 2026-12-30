// Called by progressive.cjs on the protected, watermarked two-photo gallery.
const assert = require('node:assert/strict');

module.exports = async function exhibition(browser, url) {
  for (const mode of ['denied', 'unsupported', 'native']) {
    const touch = mode === 'unsupported';
    const page = await browser.newPage({
      viewport: touch ? { width: 320, height: 568 } : { width: 980, height: 680 },
      hasTouch: touch, reducedMotion: touch ? 'reduce' : 'no-preference',
    });
    page.setDefaultTimeout(5000);
    const errors = [], requests = [];
    page.on('pageerror', e => errors.push(e.message));
    page.on('request', request => {
      const u = new URL(request.url());
      if (u.pathname.startsWith('/images/')) requests.push(u);
    });
    const key = k => page.keyboard.press(k);
    const shot = page.locator('.shot:target');
    const start = shot.getByRole('button', { name: 'Start exhibition' });
    const pause = page.getByRole('button', { name: 'Pause', exact: true });
    const resume = page.getByRole('button', { name: 'Resume', exact: true });
    const exit = page.getByRole('button', { name: 'Exit exhibition' });
    const tick = () => page.clock.fastForward(7100);
    try {
      await page.clock.install();
      if (mode !== 'native') await page.addInitScript(denied => {
        Object.defineProperty(document, 'fullscreenEnabled', { value: denied });
        window.requests = 0;
        document.exitFullscreen = async () => {};
        Element.prototype.requestFullscreen = async () => {
          window.requests++;
          throw new TypeError('Fullscreen denied');
        };
      }, mode === 'denied');
      await page.goto(url);
      await page.locator('#tile-2').click();
      const last = page.locator('.shot').last();
      await last.locator('.zoom:enabled').waitFor();
      await tick();
      assert.equal(new URL(page.url()).hash, await page.locator('#tile-2').getAttribute('href'));
      assert.equal(await page.locator('.exhibition').count(), 0);
      await key('Tab');
      const begin = last.locator('.exhibit');
      if (mode === 'native') {
        await last.getByRole('button', { name: 'Hide thumbnails' }).click();
        await begin.click();
        await pause.waitFor();
        const full = last.locator('.fullscreen');
        if (await full.count()) {
          await page.waitForFunction(() => document.fullscreenElement || document.querySelector('.fullscreen').hidden);
        }
        const entered = await page.evaluate(() => !!document.fullscreenElement);
        await tick();
        await shot.locator('#shot-1').waitFor();
        await page.mouse.move(40, 40);
        await exit.click();
        await page.waitForFunction(() => !document.fullscreenElement);
        await shot.locator('.exhibit:focus').waitFor();
        assert.equal(await page.locator('.filmstrip').count(), 0);
        if (entered) {
          // A fullscreen session chosen in the ordinary viewer belongs to it.
          await shot.locator('.fullscreen').click();
          await shot.locator('.fullscreen[aria-label="Exit fullscreen"]').waitFor();
          await start.click();
          await exit.click();
          assert(await page.evaluate(() => !!document.fullscreenElement));
          await start.click();
          await page.evaluate(() => document.exitFullscreen());
          await start.waitFor();
        }
      } else {
        await last.locator('.filmstrip [aria-current]').waitFor();
        await last.locator('.zoom').click();
        if (touch) await begin.tap();
        else {
          await begin.focus();
          await key('Enter');
        }
        await pause.waitFor();
        assert.equal(await page.evaluate(() => window.requests), Number(!touch));
        assert.equal(await page.locator('.filmstrip, .magnified, .close:visible, .controls:visible').count(), 0);
        const point = await exit.boundingBox();
        await page.clock.fastForward(3000);
        await page.locator('.exhibition.idle').waitFor();
        await page.waitForFunction(() => {
          const panel = document.querySelector('.exhibition-controls');
          const box = panel.closest('.shot').querySelector('picture').getBoundingClientRect();
          return box.width === innerWidth && box.height === innerHeight &&
            getComputedStyle(panel).opacity === '0' && getComputedStyle(panel).pointerEvents === 'none';
        });
        await page.clock.fastForward(4100);
        await shot.locator('#shot-1').waitFor();
        await shot.locator('.exhibition-controls .play:focus').waitFor();
        assert.equal(await page.locator('.filmstrip').count(), 0);
        await page.locator('.exhibition.idle').waitFor();
        const red = await shot.locator('picture img').evaluate(async img => {
          await img.decode();
          const ctx = document.createElement('canvas').getContext('2d');
          ctx.drawImage(img, 0, 0, 100, 80);
          return [...ctx.getImageData(50, 40, 1, 1).data];
        });
        assert(red[0] > 180 && red[1] < 60 && red[2] < 60, 'Missing exhibition watermark');
        if (touch) {
          // A tap where Exit was must pause without activating the hidden button.
          await page.touchscreen.tap(point.x + point.width / 2, point.y + point.height / 2);
        } else await key('Space');
        await resume.waitFor();
        await tick();
        await shot.locator('#shot-1').waitFor();
        assert.equal(await page.locator('.viewer.idle').count(), 0);
        if (touch) await resume.tap();
        else await key('Enter');
        await tick();
        await shot.locator('#shot-2').waitFor();
        if (touch) {
          await page.touchscreen.tap(160, 260);
          await exit.tap();
        } else {
          await key('Tab');
          await shot.locator('.end-exhibition:focus-visible').waitFor();
          await key('Escape');
        }
        await shot.locator('.exhibit:focus').waitFor();
        await shot.locator('.filmstrip [aria-current]').waitFor();
        await tick();
        await shot.locator('#shot-2').waitFor();
        await key('Tab');
        await start.click();
        await pause.waitFor();
        await tick();
        await shot.locator('#shot-1').waitFor();
        await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
        await resume.waitFor();
        await page.goBack();
        await page.locator('.viewer').waitFor({ state: 'hidden' });
        assert.equal(await page.locator('.exhibition, .filmstrip').count(), 0);
        if (!touch) {
          // Simulate a fullscreen grant arriving after the user has exited.
          await page.evaluate(() => {
            Element.prototype.requestFullscreen = () => new Promise(resolve => {
              window.grant = () => {
                Object.defineProperty(document, 'fullscreenElement', { value: document.querySelector('.viewer') });
                resolve();
              };
            });
            document.exitFullscreen = async () => { window.released = true; };
          });
          await page.locator('#tile-1').click();
          await start.click();
          await exit.click();
          await page.evaluate(() => window.grant());
          await page.waitForFunction(() => window.released);
          await start.waitFor();
        }
      }
      assert(requests.length && requests.every(u => ['400', '800'].includes(u.searchParams.get('w'))));
      assert.deepEqual(errors, []);
    } catch (cause) {
      throw new Error('Exhibition ' + mode, { cause });
    } finally {
      await page.close();
    }
  }
};
