// From the project root, with Playwright and its browsers installed:
// node rust/tests/customiser.cjs rust/target/debug/darkroom
// Run in an isolated network. Only the renderer round trip needs loopback.
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { spawn } = require('node:child_process');
const { once } = require('node:events');
const { createInterface } = require('node:readline');
const { chromium, firefox, webkit } = require('playwright');

const root = path.resolve(__dirname, '../..');
const file = name => path.join(root, name);
const editor = pathToFileURL(file('appearance.html')).href;
const binary = path.resolve(process.argv[2]);
const logo = file('assets/icon.png');
const example = require('../../appearance.example.json');

async function download(page) {
  const [result] = await Promise.all([
    page.waitForEvent('download'),
    page.locator('#download').press('Enter'),
  ]);
  assert.equal(result.suggestedFilename(), 'appearance.json');
  return fs.readFile(await result.path(), 'utf8');
}

async function inspect(doc) {
  // Firefox can leave fonts.ready pending on a script-disabled page.
  // These computed declarations are available independently of font loading.
  return doc.evaluate(() => {
    const css = selector => getComputedStyle(document.querySelector(selector));
    const name = css('.brand__name');
    return {
      name: name.fontSize, heading: name.fontFamily.split(',')[0].replace(/["']/g, ''),
      weight: name.fontWeight, bodyWeight: css('body').fontWeight,
      body: css('body').fontFamily.split(',')[0].replace(/["']/g, ''),
      background: css('body').backgroundColor, accent: css('.intro__index').color,
      gap: css('.book').gap, radius: css('.book img').borderRadius,
      logo: document.querySelector('.brand__logo:not([hidden])') ? css('.brand__logo').width : null,
    };
  });
}

async function renderer(browser, json, desktop, mobile) {
  const cwd = await fs.mkdtemp(path.join(os.tmpdir(), 'roundtrip-'));
  try {
    await fs.writeFile(path.join(cwd, 'appearance.json'), json);
    await fs.copyFile(logo, path.join(cwd, 'logo.png'));
    const child = spawn(binary, [], {
      cwd, env: { CONFIG_DIR: cwd, PORT: '0', NO_COLOR: '1' }, stdio: ['ignore', 'ignore', 'pipe'],
    });
    const stopped = once(child, 'exit');
    try {
      const lines = createInterface({ input: child.stderr });
      let port;
      for await (const line of lines) {
        port = line.match(/listening on http:.*:(\d+)/)?.[1];
        if (port) break;
        if (line.includes('ERROR')) throw new Error(line);
      }
      assert.ok(port, 'renderer did not start');
      for (const [width, height, expected] of [desktop, mobile]) {
        const page = await browser.newPage({ viewport: { width, height }, javaScriptEnabled: false });
        const base = 'http://127.0.0.1:' + port;
        await page.goto(base + '/featured');
        assert.deepEqual(await inspect(page), expected);
        assert.equal((await page.request.get(base + '/appearance.html')).status(), 404);
        await page.close();
      }
    } finally {
      child.kill();
      await stopped;
    }
  } finally {
    await fs.rm(cwd, { recursive: true, force: true });
  }
}

async function check(browser, screenshots) {
  const page = await browser.newPage({ viewport: { width: 1440, height: 960 } });
  page.setDefaultTimeout(30000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', request => {
    if (/^https?:/.test(request.url())) errors.push(request.url());
  });
  // WebKit's offline emulation also blocks file: navigation.
  await page.route(/^https?:/, route => route.abort());
  const load = async () => {
    await page.goto(editor);
    await page.frameLocator('iframe').locator('.book img').first().waitFor();
    return page.frames()[1];
  };
  const preview = await load();
  const initial = await inspect(preview);
  assert.equal(initial.radius, '18px');
  assert.equal(initial.gap, '12px');
  assert.equal(initial.heading, 'Inter');
  assert.equal(initial.logo, null);
  assert.equal(await preview.locator('.book img').count(), 3);
  assert.ok(await preview.locator('.book img').evaluateAll(images =>
    images.every(img => img.complete && img.naturalWidth > 0)));
  if (screenshots) await page.screenshot({ path: 'desktop.png' });

  const picker = page.getByRole('combobox');
  await picker.focus();
  await page.keyboard.press('Enter');
  assert.equal(await page.getByRole('option').count(), 8);
  await page.evaluate(async () => {
    await Promise.all([...document.fonts].map(face => face.load()));
  });
  assert.equal(await page.evaluate(() => [...document.fonts].filter(face => face.status === 'loaded').length), 12);
  await page.keyboard.press('End');
  await page.keyboard.press('Escape');
  assert.equal(await picker.getAttribute('aria-expanded'), 'false');
  assert.deepEqual(JSON.parse(await download(page)), {});

  const families = [
    ['Inter', 'Inter'], ['Playfair Display', 'Source Sans 3'],
    ['Cormorant Garamond', 'Inter'], ['Manrope', 'Manrope'],
    ['Bodoni Moda', 'DM Sans'], ['Libre Baskerville', 'Source Sans 3'],
    ['Space Grotesk', 'IBM Plex Mono'], ['Lora', 'Nunito Sans'],
  ];
  for (const [i, pair] of families.entries()) {
    await picker.focus();
    await page.keyboard.press('Space');
    await page.keyboard.press('Home');
    for (let n = 0; n < i; n++) await page.keyboard.press('ArrowDown');
    const option = page.getByRole('option').nth(i);
    assert.deepEqual(await option.evaluate(el =>
      ['strong', 'span'].map(tag => getComputedStyle(el.querySelector(tag)).fontFamily.replace(/["']/g, ''))), pair);
    await page.keyboard.press('Enter');
    const style = await inspect(preview);
    assert.deepEqual([style.heading, style.body], pair);
    await preview.waitForFunction(names => names.every(name =>
      [...document.fonts].some(f => f.family.replace(/["']/g, '') === name && f.status === 'loaded')), pair);
  }
  await page.keyboard.press('g');
  await page.keyboard.press('Enter');
  await page.locator('[name=theme]:checked').focus();
  await page.keyboard.press('ArrowRight');
  await page.locator('#cornerRadius').focus();
  await page.keyboard.press('Home');
  assert.deepEqual(JSON.parse(await download(page)), { typography: 'gallery', theme: 'ocean', cornerRadius: 0 });
  await page.locator('#cornerRadius-default').click();
  assert.deepEqual(JSON.parse(await download(page)), { typography: 'gallery', theme: 'ocean' });

  const input = page.locator('#settings');
  await input.setInputFiles(file('appearance.example.json'));
  await page.getByText(/Imported appearance/).waitFor();
  const exported = await download(page);
  assert.deepEqual(JSON.parse(exported), example);
  for (const text of [
    '{', '[]', 'null', '{"theme":"auto"}', '{"typography":null}', '{"extra":true}',
    '{"theme":"ocean","th\\u0065me":"ember"}', '{"logoSize":"56"}', '{"nameSize":16.0}',
    '{"cornerRadius":-0}', '{"gallerySpacing":3}', '{"cornerRadius":33}', '{"logoSize":81}',
    '{"nameSize":37}', '{"nameSize":16e0}', ' '.repeat(16384) + '{}',
  ]) {
    await input.setInputFiles({ name: 'bad.json', mimeType: 'application/json', buffer: Buffer.from(text) });
    await page.getByText(/Could not import/).waitFor();
    assert.equal(await download(page), exported);
  }

  await page.locator('#name').fill('Local name');
  await page.locator('#pictures').setInputFiles(logo);
  await preview.locator('.book img[src^="blob:"]').waitFor();
  await page.locator('#mark').setInputFiles(logo);
  await preview.locator('.brand__logo').waitFor();
  assert.equal(await download(page), exported);
  const storage = await page.evaluate(() => Object.values(localStorage));
  assert.deepEqual(storage.map(JSON.parse), [example]);
  const snapshot = async () => [await preview.evaluate(() => innerWidth),
    await preview.evaluate(() => innerHeight), await inspect(preview)];
  const desktop = await snapshot();
  await page.locator('#mobile').click();
  const mobile = await snapshot();
  assert.equal(mobile[0], 390);
  assert.equal(mobile[2].logo, '48px');
  assert.equal(desktop[2].logo, '56px');
  await renderer(browser, exported, desktop, mobile);

  await page.setViewportSize({ width: 320, height: 740 });
  const reloaded = await load();
  if (screenshots) await page.screenshot({ path: 'mobile.png' });
  assert.equal(await download(page), exported);
  assert.equal(await reloaded.locator('.brand__logo').isVisible(), false);
  assert.equal(await reloaded.locator('.book img').count(), 3);
  assert.equal(await reloaded.locator('.brand__name').textContent(), 'Alex Rowan');
  await picker.click();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.getByRole('option', { name: /Analog/ }).click();
  await page.locator('#reset').click();
  assert.deepEqual(JSON.parse(await download(page)), {});
  assert.equal((await inspect(reloaded)).radius, '10px');
  assert.equal(await page.evaluate(() => localStorage.length), 0);

  await page.addInitScript(() => Object.defineProperty(window, 'localStorage', {
    get() { throw new DOMException('denied', 'SecurityError'); },
  }));
  await load();
  await page.getByText(/storage unavailable/).waitFor();
  await input.setInputFiles(file('appearance.example.json'));
  await page.getByText(/Imported appearance/).waitFor();
  assert.equal(await download(page), exported);
  await page.locator('#reset').click();
  assert.deepEqual(JSON.parse(await download(page)), {});
  assert.deepEqual(errors, []);
  await page.close();
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      await check(browser, engine === chromium && process.env.SCREENSHOTS);
    } catch (error) {
      console.error(engine.name(), error);
      process.exitCode = 1;
    } finally {
      await browser.close();
    }
  }
})();
