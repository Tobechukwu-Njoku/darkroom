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

async function check(browser, layout, width, javaScriptEnabled) {
  const page = await browser.newPage({ viewport: { width, height: 980 }, javaScriptEnabled });
  const requests = [];
  page.on('request', request => requests.push(request.url()));
  await page.goto(new URL('/' + layout, process.argv[2]).href);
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
