// Exercise the protected film gallery with the strip open across resizes.
const assert = require('node:assert/strict');

module.exports = async function adaptiveThumbnails(browser, base) {
  const page = await browser.newPage({ viewport: { width: 320, height: 568 } });
  page.setDefaultTimeout(5000);
  const shot = page.locator('.shot:target');
  const toggle = shot.locator('.thumbnails');
  const strip = page.locator('.filmstrip');
  try {
    await page.goto(new URL('/film', base).href);
    await page.locator('#tile-1').click();
    await shot.locator('.zoom:enabled').waitFor();
    if (await toggle.getAttribute('aria-expanded') === 'false') await toggle.press('Space');
    await strip.locator('a[aria-current]').waitFor();

    async function measure(width, height) {
      await page.setViewportSize({ width, height });
      // Scroll snapping can reparent the strip during a resize. Measure
      // the row and its owning photo in the same layout pass.
      const { row, picture, links } = await strip.evaluate(nav => ({
        row: nav.getBoundingClientRect().toJSON(),
        picture: nav.closest('.shot').querySelector('picture').getBoundingClientRect().toJSON(),
        links: Array.from(nav.querySelectorAll('a'), a => ({
          width: a.offsetWidth, height: a.offsetHeight,
        })),
      }));
      assert(picture.height > 0 && picture.bottom <= row.top + 1);
      assert(row.bottom <= height + 1 && row.width <= width);
      assert.equal(links.length, 7);
      assert(links.every(a => a.width >= 44 && a.height >= 44));
      return links[0];
    }

    const phone = await measure(320, 568);
    assert(phone.height <= 48);
    assert(await strip.locator('.nearby').evaluate(row => {
      row.scrollLeft = row.scrollWidth;
      return row.scrollLeft > 0 && getComputedStyle(row).overflowX === 'auto';
    }));
    const landscape = await measure(844, 390);
    assert(landscape.height <= 48);
    const desktop = await measure(1440, 900);
    assert(desktop.width > 76 && desktop.height > 60);
    const short = await measure(1440, 450);
    assert(short.width < desktop.width && short.height <= 48);
    const large = await measure(2560, 1440);
    assert(large.width > desktop.width && large.height > desktop.height);
    const narrow = await measure(390, 900);
    assert(narrow.width < desktop.width && narrow.height <= 48);
  } finally {
    await page.close();
  }
};
