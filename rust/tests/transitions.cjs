// Called by progressive.cjs with blue and green watermarked photographs.
const assert = require('node:assert/strict');

module.exports = async function transitions(browser, url) {
  const page = await browser.newPage({ viewport: { width: 780, height: 900 }, reducedMotion: 'no-preference' });
  page.setDefaultTimeout(5000);
  const errors = [], requests = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('request', request => {
    const u = new URL(request.url());
    if (u.pathname.startsWith('/images/')) requests.push(u.searchParams.get('w'));
  });
  const shot = page.locator('.shot:target');
  const layer = page.locator('.crossfade');
  const cleared = () => layer.waitFor({ state: 'detached' });
  try {
    await page.clock.install();
    await page.goto(url);
    await page.locator('#tile-1').click();
    await page.locator('.shot picture img').evaluateAll(images => Promise.all(images.map(i => i.decode())));
    await page.locator('.preview').waitFor({ state: 'detached' });
    // Hold the real animations so assertions don't depend on frame timing.
    await page.evaluate(() => {
      const animate = Element.prototype.animate;
      window.fades = [];
      // A fresh matchMedia() can see the new value before the existing
      // viewer query receives its change event.
      const motion = matchMedia('(prefers-reduced-motion: no-preference)');
      motion.addEventListener('change', e => { window.motionRestored = e.matches; });
      Element.prototype.animate = function (...args) {
        const animation = animate.apply(this, args);
        if (this.matches('.crossfade')) {
          animation.pause();
          window.fades.push(animation);
        }
        return animation;
      };
    });
    const check = async (n, count) => {
      await page.waitForFunction(count => window.fades.length === count, count);
      await shot.locator('#shot-' + n + ' ~ .crossfade[aria-hidden=true] canvas').waitFor();
      assert.equal(await layer.count(), 1);
      assert.deepEqual(await layer.boundingBox(), await shot.locator('picture').boundingBox());
      const [mark, corner] = await layer.locator('canvas').evaluate(c => {
        const pixel = (x, y) => [...c.getContext('2d').getImageData(x, y, 1, 1).data];
        return [pixel(c.width / 2, c.height / 2), pixel(8, 8)];
      });
      assert(mark[0] > 180 && mark[1] < 60 && mark[2] < 60, 'Missing watermark');
      assert(corner[n === 2 ? 2 : 1] > 180, 'Wrong outgoing photograph');
      assert(await shot.locator('picture img').evaluate(img => {
        const r = img.getBoundingClientRect();
        return document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === img;
      }));
    };
    await shot.locator('.next').click();
    await check(2, 1);
    await shot.locator('.prev').click();
    await check(1, 2);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await cleared();
    await shot.locator('.next').click();
    await shot.locator('#shot-2').waitFor();
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.waitForFunction(() => window.motionRestored);
    if (!await page.locator('.filmstrip').count()) await shot.locator('.thumbnails').click();
    await shot.locator('.filmstrip a:nth-child(2)[aria-current=true]').waitFor();
    await shot.locator('.filmstrip a:first-child').press('Enter');
    await check(1, 3);
    await shot.locator('.zoom').click();
    await cleared();
    await page.keyboard.press('0');
    await shot.locator('.play').click();
    await page.clock.fastForward(7100);
    await check(2, 4);
    await page.evaluate(() => window.fades.at(-1).finish());
    await cleared();
    await page.keyboard.press('Space');
    // A native swipe changes scroll position independently of the hash.
    await page.locator('.viewer').evaluate(viewer => { viewer.scrollLeft = 0; });
    await page.waitForFunction(() => document.querySelector('.viewer').scrollLeft === 0);
    await shot.locator('#shot-2').waitFor();
    await cleared();
    await page.locator('.viewer').evaluate(viewer => { viewer.scrollLeft = viewer.clientWidth; });
    await page.evaluate(() => { Element.prototype.animate = undefined; });
    await shot.locator('.prev').click();
    await shot.locator('#shot-1').waitFor();
    await cleared();
    assert.equal(await page.evaluate(() => window.fades.length), 4);
    assert.deepEqual(requests.sort(), ['400', '400', '800', '800']);
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
};
