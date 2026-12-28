// Run by viewer.cjs with the six synthetic urban photos and share pages.
const assert = require('node:assert/strict');

async function checkFooter(page, base) {
  for (const [width, height] of [[1280, 720], [360, 500], [390, 500], [320, 500]]) {
    await page.setViewportSize({ width, height });
    await page.goto(new URL('/urban', base).href);
    await page.locator('.resume').waitFor();
    await page.evaluate(() => document.fonts.ready);
    // Exercise wrapped rights text as well as wrapping between items.
    if (width === 320) await page.locator('.site-footer').evaluate(el => { el.style.fontSize = '16px'; });
    for (const above of [0, 20]) {
      const result = await page.evaluate(async above => {
        window.scrollTo(0, document.documentElement.scrollHeight - innerHeight - above);
        await new Promise(requestAnimationFrame);
        const button = document.querySelector('.resume').getBoundingClientRect();
        const footer = document.querySelector('.site-footer');
        const covered = [...footer.children].filter(el => {
          const range = document.createRange();
          range.selectNodeContents(el);
          return [...range.getClientRects()].some(r => r.right > button.left && r.left < button.right &&
            r.bottom > button.top && r.top < button.bottom);
        }).map(el => el.textContent);
        const link = footer.querySelector('a');
        const box = link.getBoundingClientRect();
        const x = box.left + box.width / 2, y = box.top + box.height / 2;
        return { covered, x, y, hit: document.elementFromPoint(x, y) === link,
          gap: footer.getBoundingClientRect().top - button.bottom };
      }, above);
      assert.deepEqual(result.covered, [], width + 'px, ' + above + 'px above bottom');
      assert(result.gap >= 0, 'Resume must clear the footer');
      assert(result.hit, 'Site map at ' + width + 'px, ' + above + 'px above bottom');
      if (above === 20) {
        await page.mouse.click(result.x, result.y);
        await page.waitForURL(new URL('/sitemap', base).href);
      }
    }
  }
}

module.exports = async function position(browser, base) {
  const page = await browser.newPage({ viewport: { width: 360, height: 560 }, hasTouch: true });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  const go = path => page.goto(new URL(path, base).href);
  const away = () => go('/about');
  const key = 'darkroom.positions.v1';
  const read = () => page.evaluate(key => JSON.parse(localStorage.getItem(key)), key);
  const write = raw => page.evaluate(([key, raw]) => localStorage.setItem(key, raw), [key, raw]);
  const scroll = () => page.evaluate(() => scrollY);
  const link = n => page.locator('#tile-' + n);
  const resume = page.locator('.resume');
  const closed = async () => assert.equal(await page.locator('.viewer:visible').count(), 0);
  try {
    await go('/urban');
    const second = await link(2).getAttribute('href');
    const fifth = await link(5).getAttribute('href');
    const first = await link(1).getAttribute('href');
    await link(1).press('Enter');
    await page.locator('.shot:target .next:visible').press('Enter');
    await page.locator('.shot:target:has(#shot-2) .close').waitFor();
    await page.keyboard.press('Tab');
    await page.locator('.shot:target .close:focus').press('Enter');
    await page.locator('#tile-2:focus').waitFor();

    // Keep browsing after closing. Restore the tile, but resume the
    // last full photo only on request.
    await link(5).evaluate(el => window.scrollBy(0, el.getBoundingClientRect().top - 135));
    const y = await scroll();
    assert(y > 500);
    await away();
    assert.deepEqual((await read()).map(({ id, anchor, photo }) => [id, anchor, photo]),
      [['urban', fifth.slice(1), second.slice(1)]]);
    await go('/film');
    assert.equal(await resume.count(), 0);
    await link(1).tap();
    await page.locator('.shot:target .close').tap();
    await go('/urban');
    await closed();
    assert.equal(new URL(page.url()).hash, '');
    assert(Math.abs(await scroll() - y) <= 2);
    assert.equal(await page.evaluate(() => document.activeElement.tagName), 'BODY');
    assert.equal(await resume.innerText(), 'Resume photo 2');
    await page.keyboard.press('Tab');
    await page.locator('.skip:focus').waitFor();
    // The browser can set :target before delivering hashchange.
    await page.evaluate(() => {
      window.addEventListener('hashchange', () => { window.skipped = true; }, { once: true });
    });
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => window.skipped && location.hash === '#page');
    await page.keyboard.press('Tab');
    await page.locator('.resume:focus').waitFor();
    await page.keyboard.press('Enter');
    await page.locator('.shot:target:focus:has(#shot-2)').waitFor();
    await page.locator('.shot:target .close').waitFor();
    await page.keyboard.press('Tab');
    await page.locator('.shot:target .close:focus').press('Enter');
    await page.locator('#tile-2:focus').waitFor();
    assert.equal(await resume.count(), 0);
    await away();
    await go('/film');
    await resume.tap();
    await page.locator('.shot:target:has(#shot-1)').waitFor();

    // Reorder IDs in the response without changing scripts or ordinal
    // close links. Then replace the remembered photo altogether.
    const swap = async (route, a, b) => {
      const response = await route.fetch();
      const html = (await response.text()).replaceAll(a, 'SWAP_ID').replaceAll(b, a).replaceAll('SWAP_ID', b);
      await route.fulfill({ response, body: html });
    };
    await page.route('**/urban?swap', r => swap(r, second.slice(1), fifth.slice(1)));
    await go('/urban?swap');
    assert.equal(await resume.innerText(), 'Resume photo 5');
    assert.equal(await resume.getAttribute('href'), second);
    assert(await scroll() > 500);
    await resume.tap();
    await page.locator('.shot:target .close').tap();
    await page.locator('#tile-5:focus').waitFor();
    await away();
    await page.route('**/urban?removed', r => swap(r, second.slice(1), 'photo-' + '0'.repeat(32)));
    await go('/urban?removed');
    await closed();
    assert.equal(await resume.count(), 0);
    assert.equal(await scroll(), 0);

    // Shared pages without a fragment, direct fragments, and history
    // traversal must win over any local position.
    await go('/photo/urban.' + fifth.slice(1));
    await page.locator('.shot[autofocus]:has(#shot-5) .close').tap();
    await page.locator('#tile-5:focus').waitFor();
    await away();
    await go('/urban#page');
    await closed();
    assert.equal(await resume.count(), 0);
    assert(await scroll() < 500);
    await go('/urban' + first);
    await page.locator('.shot:target:has(#shot-1) .close').tap();
    await page.locator('#tile-1:focus').waitFor();
    await away();
    await go('/urban');
    await page.evaluate(() => window.scrollTo(0, 215));
    await away();
    await write(JSON.stringify([{ id: 'urban', photo: null, anchor: fifth.slice(1), offset: 0.5 }]));
    await page.goBack();
    await page.waitForFunction(() => Math.abs(scrollY - 215) <= 2);
    await closed();

    // Leaving the full viewer centres that tile on a fresh visit.
    // Old records are evicted, without adding labels, paths or images.
    await away();
    await write(JSON.stringify(Array.from({ length: 12 }, (_, i) => ({
      id: 'other' + i, photo: null, anchor: first.slice(1), offset: 0.5,
    }))));
    await go('/urban' + fifth);
    await page.locator('.shot:target:has(#shot-5)').waitFor();
    await away();
    const saved = await read();
    assert.equal(saved.length, 12);
    assert.deepEqual(saved[0], { id: 'urban', photo: fifth.slice(1), anchor: fifth.slice(1), offset: 0.5 });
    assert.equal(saved.at(-1).id, 'other10');
    await go('/urban');
    await closed();
    assert(Math.abs(await link(5).evaluate(el => {
      const rect = el.getBoundingClientRect();
      return (rect.top + rect.bottom - innerHeight) / 2;
    })) <= 2);

    // Input before pageshow cancels the pending scroll even at the top.
    await away();
    await write(JSON.stringify([{ id: 'urban', photo: null, anchor: fifth.slice(1), offset: 0.5 }]));
    await page.addInitScript(() => {
      if (location.search === '?early') document.addEventListener('DOMContentLoaded', () => {
        document.querySelector('#tile-1').focus({ preventScroll: true });
      });
    });
    await go('/urban?early');
    assert.equal(await scroll(), 0);
    await page.locator('#tile-1:focus').waitFor();
    await away();
    for (const raw of ['{', JSON.stringify([{ id: 'urban', photo: 'https://invalid.example/',
      anchor: fifth.slice(1), offset: 42 }])]) {
      await write(raw);
      await go('/urban');
      assert.equal(await resume.count(), 0);
      assert.equal(await scroll(), 0);
      await away();
    }
    await go('/urban' + second);
    await page.locator('.shot:target:has(#shot-2) .close').waitFor();
    await away();
    await checkFooter(page, base);
    await page.setViewportSize({ width: 360, height: 560 });

    await page.addInitScript(() => {
      Object.defineProperty(window, 'localStorage', { get() { throw new Error('denied'); } });
    });
    await go('/urban');
    assert.equal(await resume.count(), 0);
    await link(2).tap();
    await page.locator('.shot:target .close').tap();
    await page.locator('#tile-2:focus').waitFor();
    await away();
    assert.deepEqual(errors, []);
  } catch (error) {
    const state = await page.evaluate(() => [location.pathname, location.hash,
      document.activeElement.id, document.activeElement.className, scrollY]);
    throw new Error(browser.browserType().name() + ' ' + JSON.stringify({ state, errors }), { cause: error });
  } finally {
    await page.close();
  }
};
