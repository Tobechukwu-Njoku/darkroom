// Called by viewer.cjs on a synthetic site. Stop at a validation error.
const assert = require('node:assert/strict');

module.exports = async function favourites(browser, base, exif, checkIcon) {
  const context = await browser.newContext({ viewport: { width: 320, height: 568 }, hasTouch: true });
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  const errors = [], requests = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', request => requests.push(request));
  const go = path => page.goto(new URL(path, base).href);
  const key = k => page.keyboard.press(k);
  const open = page.locator('#show-favourites');
  const panel = page.locator('#favourites');
  const heart = page.locator('.favourite:visible');
  const firstThumb = page.locator('.filmstrip a').first();
  const marked = page.locator('.filmstrip .saved-thumbnail');
  async function checkFirst(saved) {
    const label = await page.locator('#tile-1').getAttribute('aria-label');
    assert.equal(await firstThumb.getAttribute('aria-label'), label + (saved ? ', saved to favourites' : ''));
    assert.equal(await marked.count(), Number(saved));
    assert.equal(await firstThumb.evaluate(a => getComputedStyle(a, '::after').content.includes('♥')), saved);
  }
  const field = name => panel.locator('[name="' + name + '"]');
  const choice = async () => {
    await page.locator('.shot:target picture img').evaluate(img => img.decode());
    await heart.tap();
    assert.equal(await heart.getAttribute('aria-pressed'), 'true');
    return heart.getAttribute('data-key');
  };
  try {
    // Language parameters have no effect with multilingual navigation off.
    await go('/urban?lang=fr');
    assert.equal(await open.getAttribute('aria-label'), 'Favourites (0)');
    await page.locator('#tile-1').focus();
    await key('Enter');
    await page.locator('.shot:target:focus .close').waitFor();
    await page.locator('.shot:target .zoom:enabled').waitFor();
    const playback = await page.locator('.shot:target .fullscreen').count() ? ['play', 'fullscreen'] : ['play'];
    for (const control of ['close', 'prev', 'zoom', ...playback, 'thumbnails', 'exhibit', 'next', 'permalink', 'enquire', 'favourite']) {
      await key('Tab');
      await page.locator('.shot:target .' + control + ':focus').waitFor();
    }
    await key('Space');
    assert.equal(await heart.getAttribute('aria-pressed'), 'true');
    await checkFirst(true);
    await key('Enter');
    assert.equal(await heart.getAttribute('aria-pressed'), 'false');
    await checkFirst(false);
    await key('+');
    await page.locator('.shot:target.magnified').waitFor();
    const first = await choice();
    if (exif) {
      const title = await page.locator('.intro h1').textContent();
      const saved = await page.evaluate(() => JSON.parse(localStorage.getItem('darkroom.favourites.v1')));
      assert.equal(saved[0].label, title + ' · Photo 1 of 6');
    }
    assert.equal(first, 'urban.' + new URL(page.url()).hash.slice(1));
    assert.equal(await page.locator('.shot:target.magnified').count(), 1);
    await key('0');
    await page.locator('.magnified').waitFor({ state: 'detached' });
    await page.reload();
    await page.locator('.favourite:visible[aria-pressed=true]').waitFor();
    await checkFirst(true);
    await page.locator('.shot:target .next').tap();
    await page.locator('#shot-2 ~ .filmstrip').waitFor();
    await checkFirst(true);
    assert.equal(await firstThumb.getAttribute('aria-current'), null);
    // A second tab can change a non-current, reused thumbnail.
    const other = await context.newPage();
    await other.goto(new URL('/urban', base).href);
    await other.locator('#tile-1 img').evaluate(img => img.decode());
    await other.evaluate(() => { HTMLCanvasElement.prototype.getContext = () => null; });
    await other.locator('#tile-1').tap();
    async function checkNumber(selector) {
      const link = other.locator(selector + ' .saved-thumbnail');
      assert.equal(await link.textContent(), '1');
      assert(await link.evaluate(a => {
        const heart = getComputedStyle(a, '::after');
        const box = a.getBoundingClientRect();
        const bottom = box.top + a.clientTop + parseFloat(heart.top) + parseFloat(heart.height);
        const range = document.createRange();
        range.selectNodeContents(a.firstChild);
        const text = range.getBoundingClientRect();
        return box.width >= 44 && box.height >= 44 && text.top >= bottom && text.bottom <= box.bottom;
      }), selector + ' number must clear the heart');
    }
    await checkNumber('.filmstrip');
    await other.locator('.show-grid').tap();
    await checkNumber('.photo-grid');
    await other.keyboard.press('Escape');
    const saved = await other.evaluate(() => {
      const value = localStorage.getItem('darkroom.favourites.v1');
      localStorage.removeItem('darkroom.favourites.v1');
      return value;
    });
    await marked.waitFor({ state: 'detached' });
    await checkFirst(false);
    await other.evaluate(value => localStorage.setItem('darkroom.favourites.v1', value), saved);
    await marked.waitFor();
    await other.close();
    await checkFirst(true);
    const width = await firstThumb.evaluate(a => a.offsetWidth);
    await firstThumb.tap({ position: { x: width / 2, y: 7 } });
    await page.locator('#shot-1 ~ .filmstrip .saved-thumbnail[aria-current]').waitFor();
    assert.equal(await heart.getAttribute('aria-pressed'), 'true');
    await page.locator('.close:visible').click();

    await go('/film');
    await page.setViewportSize({ width: 568, height: 280 });
    await page.locator('#tile-1').tap();
    await checkFirst(false);
    if (exif) await page.locator('.shot:target .exif').waitFor();
    const second = await choice();
    await page.locator('.shot:target .close').tap();
    await open.focus();
    const beforeReview = requests.length;
    await key('Enter');
    await panel.locator('.close:focus').waitFor();
    await checkIcon(page, '#favourites .close');
    assert.equal(await panel.locator('li img[src^="data:image/jpeg"]').count(), 2);
    assert.deepEqual(await panel.locator('a').evaluateAll(links => links.map(a => a.getAttribute('href'))),
      [first, second].map(id => '/' + id.replace('.', '#')));
    await key('Escape');
    await page.locator('#show-favourites:focus').waitFor();
    await open.tap();
    await page.touchscreen.tap(2, 2);
    await page.locator('#show-favourites:focus').waitFor();
    await page.setViewportSize({ width: 320, height: 568 });
    await open.tap();
    await panel.locator('summary').tap();
    // A history change can leave a viewer behind the modal. Zoom shortcuts
    // must not consume text, pan the background or request an original.
    const previousHash = await page.evaluate(() => {
      const previous = location.hash;
      location.hash = document.querySelector('#tile-1').hash;
      return previous;
    });
    await page.locator('.shot:target .zoom:enabled').waitFor();
    await field('message').focus();
    await page.keyboard.type('+=-0');
    assert.equal(await field('message').inputValue(), '+=-0');
    assert.equal(await page.locator('.magnified').count(), 0);
    await page.evaluate(hash => { location.hash = hash; }, previousHash);
    await field('name').fill('  ');
    await field('email').fill('visitor@example.org');
    await field('message').fill('A pair of prints?');
    assert(await panel.evaluate(el => el.scrollWidth <= el.clientWidth));
    // Ordinary image URLs already carry a photo revision. Neither a
    // selection key nor a request for another gallery belongs here.
    assert(requests.every(r => r.method() === 'GET' && !r.url().includes('/contact?') &&
      !r.url().includes('favourite') && !r.url().includes(first) && !r.url().includes(second)));
    // Full Chromium can request the site icon when the viewport changes.
    assert.deepEqual(requests.slice(beforeReview).map(r => r.url())
      .filter(url => url !== new URL('/favicon.png', base).href), []);
    const sending = page.waitForRequest(r => r.method() === 'POST');
    await panel.locator('button[type=submit]').tap();
    const post = await sending;
    assert.equal(post.url(), new URL('/contact', base).href);
    assert.deepEqual(new URLSearchParams(post.postData()).getAll('favourite'), [first, second]);
    await page.locator('#name-error').waitFor();
    assert.equal(await page.locator('textarea').inputValue(), 'A pair of prints?');
    assert.deepEqual(await page.locator('input[name=favourite]').evaluateAll(rows => rows.map(r => r.value)), [first, second]);
    await go('/urban');
    // Two existing favourites can have the same gallery and description.
    await page.evaluate(() => {
      const key = 'darkroom.favourites.v1';
      const saved = JSON.parse(localStorage.getItem(key));
      for (const item of saved) item.label = 'Coast · Sunset';
      localStorage.setItem(key, JSON.stringify(saved));
    });
    await open.click();
    const item = (role, position) => panel.getByRole(role, {
      name: (role === 'button' ? 'Remove ' : '') + 'Favourite ' + position + ', Coast · Sunset', exact: true,
    });
    for (const [index, key] of [first, second].entries()) {
      assert.equal(await item('link', index + 1).getAttribute('href'), '/' + key.replace('.', '#'));
      assert.equal(await item('button', index + 1).count(), 1);
    }
    await item('button', 1).click();
    assert.equal(await item('link', 1).getAttribute('href'), '/' + second.replace('.', '#'));
    assert.equal(await panel.locator('input[name=favourite]').inputValue(), second);
    assert.equal(await panel.locator('li button:focus').count(), 1);
    await panel.locator('.clear').click();
    await panel.locator('.close:focus').waitFor();
    await page.reload();
    await open.click();
    assert.equal(await panel.locator('li').count(), 0);
    assert(await panel.locator('summary').isHidden());

    // Denied reads leave no inert controls. A quota error must not claim success.
    await page.addInitScript(() => {
      Storage.prototype.setItem = () => { throw new Error('full'); };
    });
    await go('/urban');
    await page.locator('#tile-1').tap();
    await heart.tap();
    assert.equal(await heart.getAttribute('aria-pressed'), 'false');
    assert.match(await page.locator('.shot:target .saved').innerText(), /storage/);
    await checkFirst(false);
    await page.addInitScript(() => {
      Object.defineProperty(window, 'localStorage', { get() { throw new Error('denied'); } });
    });
    await go('/urban');
    assert(await open.isHidden());
    await page.locator('#tile-1').tap();
    assert.equal(await heart.count(), 0);
    await checkFirst(false);
    await page.locator('.shot:target .zoom').tap();
    await page.locator('.shot:target.magnified .zoom').tap();
    await page.locator('.shot:target .next').tap();
    await page.locator('.enquire:visible').tap();
    await page.locator('input[name=photo]').waitFor({ state: 'attached' });
    assert.deepEqual(errors, []);
  } catch (cause) {
    throw new Error(browser.browserType().name() + ' favourites ' + errors, { cause });
  } finally {
    await context.close();
  }
};
