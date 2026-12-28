// With Playwright installed, run against a warm site with distinct local
// photos in each layout. node rust/tests/pictures.cjs http://127.0.0.1:8080
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');

const cases = {
  featured: [390, 768, 1280, 1680],
  fauna: [390, 768, 1280, 1680],
  people: [390, 768, 1440],
  landscape: [390, 768, 1440],
  urban: [390, 768, 1440],
  film: [320, 390, 768, 1440],
};

// A source in a display:contents picture can take the first grid row,
// pushing the image against the controls. Placeholders have no sources.
async function checkViewer(page, layout, javaScriptEnabled) {
  await page.locator('#tile-1').click();
  const shot = page.locator('.shot:target');
  await shot.locator('picture source').first().waitFor({ state: 'attached' });
  await shot.locator('img').waitFor();
  const radius = () => shot.locator('picture img').evaluate(img => getComputedStyle(img).borderRadius);
  const fitted = layout === 'film' ? '0px' : '8px';
  assert.equal(await radius(), fitted);
  if (javaScriptEnabled) {
    for (const size of [0, 4, 32]) {
      await page.evaluate(px => document.documentElement.style.setProperty('--corner-radius', px + 'px'), size);
      assert.equal(await radius(), layout === 'film' ? '0px' : Math.min(size, 8) + 'px');
    }
    await page.evaluate(() => document.documentElement.style.removeProperty('--corner-radius'));
    await shot.locator('.zoom').click();
    assert.equal(await radius(), '0px');
    await page.keyboard.press('0');
    assert.equal(await radius(), fitted);
  }
  const { dx, dy, fits, x, y } = await shot.evaluate(el => {
    const img = el.querySelector('img');
    const box = img.getBoundingClientRect();
    const close = el.querySelector('.close').getBoundingClientRect();
    const top = close.top + close.bottom;
    const bottom = el.querySelector('.controls').getBoundingClientRect().top;
    const gapAbove = box.top - top;
    return {
      dx: (box.left + box.right - innerWidth) / 2,
      dy: (box.top + box.bottom - top - bottom) / 2,
      fits: box.top >= close.bottom && box.bottom <= bottom + 1 && bottom < innerHeight &&
        Math.abs(box.height - box.width * img.naturalHeight / img.naturalWidth) < 2,
      x: gapAbove > box.left ? innerWidth / 2 : box.left / 2,
      y: gapAbove > box.left ? top + gapAbove / 2 : (box.top + box.bottom) / 2,
    };
  });
  assert(fits && Math.abs(dx) <= 1 && Math.abs(dy) <= 1, 'Photo offset ' + [dx, dy]);
  await shot.locator('img').click();
  assert(await shot.isVisible());
  await page.mouse.click(x, y);
  await page.locator('#tile-1:focus').waitFor();
}

async function check(browser, layout, width, javaScriptEnabled) {
  const page = await browser.newPage({ viewport: { width, height: 980 }, javaScriptEnabled });
  const requests = [];
  page.on('request', request => requests.push(request.url()));
  await page.goto(new URL('/' + layout, process.argv[2]).href);
  const radii = await page.locator('.frame img').evaluateAll(images =>
    images.map(img => getComputedStyle(img).borderRadius));
  if (layout === 'featured') {
    assert.equal(radii[0], width < 700 ? '10px' : '18px');
  } else {
    const radius = layout === 'film' ? '0px' : width < 700 ? '10px' : '14px';
    assert(radii.every(value => value === radius), layout + ' corners');
  }
  const { src, expected } = await page.evaluate(() => {
    const hints = [...document.querySelectorAll('link[as=image]')].filter(h => matchMedia(h.media).matches);
    if (hints.length !== 1) throw Error('Expected one matching preload');
    const hint = hints[0];
    const candidates = hint.getAttribute('imagesrcset');
    const image = [...document.querySelectorAll('.frame img')].find(img => {
      const first = img.parentNode.querySelector('source');
      return first?.srcset === candidates && first.type === hint.type;
    });
    if (!image?.naturalWidth) throw Error('Missing hinted image');
    const slot = hint.getAttribute('imagesizes');
    // The book layouts use the same responsive sizes list on the hint and
    // the picture. Compare the chosen candidate to the actual image width.
    // Film retains a separate hint for each strip breakpoint.
    const book = image.closest('.book');
    if (book && image.parentNode.querySelector('source').sizes !== slot) {
      throw Error('Preload and picture disagree about slot sizes');
    }
    const pixels = book ? image.getBoundingClientRect().width
      : parseFloat(slot) * (slot.endsWith('vw') ? innerWidth / 100 : 1);
    const entries = candidates.split(', ').map(candidate => candidate.split(' '));
    const [url] = entries.find(([, w]) => parseInt(w, 10) >= pixels) ?? entries.at(-1);
    return { src: image.currentSrc, expected: new URL(url, location.href).href };
  });
  assert.equal(src, expected);
  assert.deepEqual(requests.filter(url => new URL(url).pathname === new URL(src).pathname), [src]);
  if (layout === 'featured' && width === 390) {
    // A rounded focus ring on the link can exclude its corners from hit testing.
    await page.locator('.skip').focus();
    await page.keyboard.press('Enter');
    await page.keyboard.press('Tab');
    const tile = page.locator('#tile-1:focus-visible');
    await tile.waitFor({ timeout: 5000 });
    const href = await tile.getAttribute('href');
    const { x, y } = await tile.boundingBox();
    await page.mouse.click(x + 1, y + 1);
    const shot = page.locator('.shot:target');
    await shot.waitFor({ state: 'visible', timeout: 5000 });
    assert.equal('#' + await shot.getAttribute('id'), href);
  }
  if (width === 390 && ['landscape', 'film'].includes(layout)) {
    await checkViewer(page, layout, javaScriptEnabled);
  }
  await page.close();
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      for (const [layout, widths] of Object.entries(cases)) {
        for (const width of widths) {
          for (const scripting of [false, true]) {
            try {
              await check(browser, layout, width, scripting);
            } catch (cause) {
              throw Error(engine.name() + ' ' + layout + ' at ' + width + ', scripting ' + scripting, { cause });
            }
          }
        }
      }
    } finally {
      await browser.close();
    }
  }
})();
