// Called by progressive.cjs with a long, protected gallery.
const assert = require('node:assert/strict');

module.exports = async function viewerGrid(browser, base) {
  const page = await browser.newPage({ viewport: { width: 320, height: 480 }, hasTouch: true });
  page.setDefaultTimeout(5000);
  const errors = [], requests = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('request', request => {
    const url = new URL(request.url());
    if (url.pathname.startsWith('/images/')) requests.push(url);
  });
  const key = k => page.keyboard.press(k);
  const shot = page.locator('.shot:target');
  const expand = page.getByRole('button', { name: 'Show all photos' });
  const dialog = page.getByRole('dialog', { name: 'All photos' });
  const links = dialog.locator('a');
  const current = dialog.locator('a[aria-current=true]');
  const focused = async n => {
    const link = dialog.locator('a:nth-child(' + n + '):focus');
    await link.waitFor();
    assert(await link.evaluate(a => {
      const r = a.getBoundingClientRect();
      const grid = a.parentElement.getBoundingClientRect();
      return r.top >= grid.top - 1 && r.bottom <= grid.bottom + 1 &&
        r.width >= 44 && r.height >= 44 && grid.right <= innerWidth && grid.bottom <= innerHeight &&
        a.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
    }), 'Focused thumbnail must fit');
  };
  try {
    await page.clock.install();
    await page.goto(new URL('/film', base).href);
    await page.locator('#tile-39').tap();
    await shot.locator('.zoom:enabled').tap();
    await shot.locator('.favourite').tap();
    const original = page.url();
    assert.equal(await shot.locator('.filmstrip a').count(), 7);
    // Model unloaded photos independently of the browser's preload range.
    // Include a photo with no published copies and record even cache hits.
    const allowed = await page.evaluate(() => {
      // Drop the fallback first so this fixture change cannot itself
      // start a new request through the native picture element.
      document.querySelector('#tile-1 img').removeAttribute('src');
      document.querySelector('#tile-1 source').remove();
      for (const img of document.querySelectorAll('.frame img, .shot picture img')) {
        if (!img.closest('#tile-39, .shot:target')) Object.defineProperty(img, 'naturalWidth', { value: 0 });
      }
      window.added = [];
      const descriptor = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'src');
      Object.defineProperty(HTMLImageElement.prototype, 'src', {
        ...descriptor, set(src) { window.added.push(src); descriptor.set.call(this, src); },
      });
      return Array.from(document.querySelectorAll('.frame source'), source => source.srcset.split(' ')[0]);
    });
    await expand.press('Enter');
    await focused(39);
    assert.equal(await links.count(), 48);
    assert.equal(await current.getAttribute('href'), new URL(original).hash);
    assert.match(await current.getAttribute('aria-label'), /saved to favourites/);
    const pixel = await dialog.locator('.saved-thumbnail[aria-current] canvas').evaluate(c =>
      Array.from(c.getContext('2d').getImageData(c.width / 2, c.height / 2, 1, 1).data));
    assert(pixel[0] > 180 && pixel[1] < 60 && pixel[2] < 60);
    await links.nth(39).locator('img').waitFor();
    const added = await page.evaluate(() => window.added);
    assert(added.length > 0 && added.length < 24 && added.every(url => allowed.includes(url)));
    assert(!added.includes(allowed[0]));
    await key('0');
    await key('ArrowRight');
    await focused(40);
    await key('ArrowLeft');
    await focused(39);
    await key('Home');
    await focused(1);
    await links.nth(1).locator('img').waitFor();
    assert.equal(await links.first().textContent(), '1');
    assert.equal(await current.locator('canvas').count(), 0);
    const columns = await links.evaluateAll(list => list.filter(a => a.offsetTop === list[0].offsetTop).length);
    await key('ArrowDown');
    await focused(columns + 1);
    await key('ArrowUp');
    await focused(1);
    await key('End');
    await focused(48);
    await key('Escape');
    await shot.locator('.show-grid:focus').waitFor();
    assert.equal(page.url(), original);
    assert.equal(await page.locator('.magnified').count(), 1);
    assert.equal(await page.locator('.photo-grid').count(), 0);

    await expand.tap();
    await focused(39);
    // WebKit can update layout before delivering the viewer's resize event.
    await page.evaluate(() => window.addEventListener('resize', () => { window.gridResized = true; }, { once: true }));
    await page.setViewportSize({ width: 568, height: 280 });
    await page.waitForFunction(() => window.gridResized);
    await focused(39);
    await dialog.getByRole('button', { name: 'Back to photo' }).tap();
    await shot.locator('.show-grid:focus').waitFor();
    await shot.locator('.play').tap();
    await expand.tap();
    await page.clock.fastForward(8000);
    assert.equal(page.url(), original);
    assert.equal(await page.locator('.viewer.idle').count(), 0);
    await key('Home');
    await key('Enter');
    await page.locator('.shot:target:focus #shot-1').waitFor();
    await shot.locator('.filmstrip a[aria-current]').waitFor();
    assert.equal(await shot.locator('.filmstrip a').count(), 7);
    await expand.tap();
    await links.last().tap();
    await shot.locator('#shot-48').waitFor();
    await expand.tap();
    await focused(48);
    await page.goBack();
    await shot.locator('#shot-1').waitFor();
    await dialog.waitFor({ state: 'detached' });
    await shot.locator('.filmstrip [aria-current]').waitFor();
    assert(await page.evaluate(allowed => window.added.every(url => allowed.includes(url)), allowed));
    assert(requests.length);
    assert.deepEqual(requests.filter(url => url.searchParams.get('w') !== '400' || url.searchParams.has('original')), []);
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
};
