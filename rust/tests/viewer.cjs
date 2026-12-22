// Run against the default Rust site with Playwright and its browsers installed:
// node rust/tests/viewer.cjs http://127.0.0.1:8080
// Browser automation only. No script runs in the served document.
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');

// Measure the painted X inside the rim. A centred line box can still
// leave a font's multiplication sign visibly below the centre.
async function checkClose(page, selector) {
  const link = page.locator(selector);
  const { width, height } = await link.boundingBox();
  assert.deepEqual([width, height], [44, 44]);
  const png = await link.screenshot();
  const icon = await page.evaluateHandle(data => {
    const image = new Image();
    image.src = 'data:image/png;base64,' + data;
    return image;
  }, png.toString('base64'));
  // Firefox with scripting disabled loads images but never resolves decode().
  await page.waitForFunction(image => image.complete, icon);
  const [dx, dy] = await icon.evaluate(image => {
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
    return [centre(xs) - image.width / 2, centre(ys) - image.height / 2];
  });
  await icon.dispose();
  assert(Math.abs(dx) <= 1 && Math.abs(dy) <= 1, selector + ' X offset ' + [dx, dy]);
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
    await focused('#shot-' + n);
    await visible(n);
  };
  const visible = async n => {
    // Wait for native scroll snap, then check the actual hit target.
    const close = page.locator('#shot-' + n + ' .close');
    await close.waitFor();
    for (let i = 0; i < 100; i++) {
      const snapped = await close.evaluate(e => {
        const r = e.getBoundingClientRect();
        return Math.abs(e.parentElement.getBoundingClientRect().x) < 1 &&
          document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === e;
      });
      if (snapped) {
        assert.equal(await page.locator('.shot .close:visible').count(), 1);
        return;
      }
      await page.waitForTimeout(30);
    }
    assert.fail('Viewer did not settle on an unobstructed shot ' + n);
  };
  const close = async n => {
    await key('Tab');
    await focused('#shot-' + n + ' .close');
    await key('Enter');
    await focused('#tile-' + n);
    assert.equal(await page.locator(':popover-open, .viewer:visible').count(), 0);
  };
  const navigate = async (from, direction, to) => {
    for (let i = 0; i < (direction === 'prev' ? 2 : 3); i++) await key('Tab');
    await focused('#shot-' + from + ' .' + direction);
    await key('Enter');
    await focused('#shot-' + to);
    await visible(to);
  };

  await page.goto(new URL('/urban', process.argv[2]).href);
  if (width === 1440) {
    for (const panel of ['about', 'contact']) {
      const trigger = 'nav [popovertarget="panel-' + panel + '"]';
      await page.locator(trigger).focus();
      await key('Enter');
      await focused('#panel-' + panel + ' .close');
      await checkClose(page, '#panel-' + panel + ' .close');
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
  }

  const count = await page.locator('.frame').count();
  await firstTile();
  for (let n = 2; n <= count; n++) {
    await key('Tab');
    await focused('#tile-' + n);
  }
  await open(count);
  await navigate(count, 'next', 1);
  await checkClose(page, '#shot-1 .close');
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
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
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
    } finally {
      await browser.close();
    }
  }
})();
