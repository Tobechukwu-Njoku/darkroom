// Run from the project root with Playwright and its browsers, pngjs@7.0.0
// and jsqr@1.4.0 installed for testing: node rust/tests/studio-qr.cjs
const assert = require('node:assert/strict');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { readFile } = require('node:fs/promises');
const { chromium, firefox, webkit } = require('playwright');
const { PNG } = require('pngjs');
const jsQR = require('jsqr');

const studio = pathToFileURL(path.resolve(__dirname, '../../appearance.html')).href;
const photo = 'photo-67fab3d7297594785a8f199ed18a58ad';
const gallery = 'https://photos.example/coast';
const limit = gallery + '?q=' + 'a'.repeat(512 - gallery.length - 3);

async function checkFile(download, url) {
  assert.equal(download.suggestedFilename(), 'darkroom-qr.png');
  const { data, width, height } = PNG.sync.read(await readFile(await download.path()));
  assert.equal(width, height);
  assert.ok(width >= 1200);
  const code = jsQR(new Uint8ClampedArray(data), width, height, { inversionAttempts: 'dontInvert' });
  assert.ok(code, 'download should scan');
  assert.deepEqual(Buffer.from(code.binaryData), Buffer.from(url));

  // QR side length is 17 + 4 * version. Check the full four-module quiet zone.
  const scale = width / (17 + 4 * code.version + 8);
  assert.ok(Number.isInteger(scale));
  const border = 4 * scale;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const i = 4 * (y * width + x);
      const value = data[i];
      if ((value !== 0 && value !== 255) || data[i + 1] !== value ||
          data[i + 2] !== value || data[i + 3] !== 255) assert.fail('expected opaque black and white');
      if (!value && (x < border || x >= width - border || y < border || y >= height - border)) {
        assert.fail('white border cropped');
      }
    }
  }
}

async function check(browser) {
  // WebKit's offline emulation also blocks the local Studio file.
  const page = await browser.newPage({ viewport: { width: 320, height: 740 } });
  await page.route(/^https?:/, route => route.abort());
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', request => {
    if (!/^(file|data|blob|about):/.test(request.url())) errors.push(request.url());
  });
  await page.goto(studio);
  const open = page.getByRole('button', { name: 'QR code', exact: true });
  await open.press('Enter');
  const dialog = page.getByRole('dialog', { name: 'QR code for print' });
  assert.ok(await dialog.getByRole('heading', { name: 'QR code for print' }).isVisible());
  assert.ok(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth && el.offsetWidth <= innerWidth));
  const input = dialog.getByLabel('Public gallery or photo URL');
  const create = dialog.getByRole('button', { name: 'Create QR code' });
  const save = dialog.getByRole('button', { name: 'Download QR PNG' });
  assert.ok(await input.evaluate(el => el === document.activeElement));
  for (const url of [
    gallery, 'http://photos.example:8080/', gallery + '#' + photo, gallery + '#shot-2',
    'https://photos.example/photo/coast.' + photo + '#' + photo,
    'HTTPS://Photos.example:443/%e2%98%83?print=a%2Fb+%26&copy=1#' + photo + '-2',
    'https://café.example/été#' + photo, limit,
  ]) {
    await input.fill(url);
    assert.equal(await save.isVisible(), false);
    await create.press('Enter');
    assert.equal(await dialog.getByRole('status').textContent(), '');
    assert.equal(await dialog.locator('#qrDestination').textContent(), url);
    assert.ok(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth));
    assert.ok(await save.evaluate(el => el === document.activeElement));
    const [download] = await Promise.all([page.waitForEvent('download'), save.press('Enter')]);
    await checkFile(download, url);
  }
  for (const url of [
    '', '/coast', 'file:///coast', 'javascript:void(0)', 'https:///coast',
    'https://@photos.example', 'https://user:pass@photos.example', 'https://bad..example',
    'https://photos.example:0/', 'https://photos.example:99999/', 'https://photos.example:/',
    gallery + '\\test', gallery + '\nother', gallery + '%2g', gallery + ' ', limit + 'x',
    limit.slice(0, -1) + 'é',
  ]) {
    await input.fill(url);
    await create.press('Enter');
    assert.equal(await input.getAttribute('aria-invalid'), 'true');
    const message = await dialog.getByRole('status').textContent();
    assert.match(message, Buffer.byteLength(url) > 512 ? /512/ : url.includes('@') ? /password/ : /https/);
    assert.equal(await save.isVisible(), false);
    assert.equal(await dialog.locator('#qrDestination').textContent(), '');
  }
  await input.fill(gallery);
  await create.press('Enter');
  await page.keyboard.press('Escape');
  await dialog.waitFor({ state: 'hidden' });
  assert.ok(await open.evaluate(el => el === document.activeElement));
  await open.press('Enter');
  assert.equal(await input.inputValue(), '');
  assert.equal(await save.isVisible(), false);
  await dialog.getByRole('button', { name: 'Close' }).press('Enter');
  // QR work must not add any keys or link text to an appearance download.
  await page.locator('#goExport').press('Enter');
  page.once('dialog', prompt => prompt.accept());
  const [settings] = await Promise.all([page.waitForEvent('download'), page.locator('#download').press('Enter')]);
  assert.deepEqual(JSON.parse(await readFile(await settings.path(), 'utf8')), {});
  assert.deepEqual(await page.evaluate(() => [localStorage.length, sessionStorage.length]), [0, 0]);
  assert.deepEqual(errors, []);
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      await check(browser);
    } catch (error) {
      console.error(engine.name(), error);
      process.exitCode = 1;
    } finally {
      await browser.close();
    }
  }
})();
