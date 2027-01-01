// From the project root, with Playwright and its browsers installed:
// node rust/tests/customiser.cjs rust/target/debug/darkroom
// node rust/tests/customiser.cjs --settings-only  (no server binary needed)
// node rust/tests/customiser.cjs --portfolio-only (local gallery preview)
// node rust/tests/customiser.cjs rust/target/debug/darkroom --backgrounds-only
// node rust/tests/customiser.cjs [rust/target/debug/darkroom] --themes-only
// node rust/tests/customiser.cjs [rust/target/debug/darkroom] --text-only
// Photo text, previews and profiles, plus protected delivery with a binary.
// Run in an isolated network. Only the renderer round trip needs loopback.
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { spawn, spawnSync } = require('node:child_process');
const { once } = require('node:events');
const { createHash } = require('node:crypto');
const { createInterface } = require('node:readline');
const { chromium, firefox, webkit } = require('playwright');

const root = path.resolve(__dirname, '../..');
const file = name => path.join(root, name);
const editor = pathToFileURL(file('appearance.html')).href;
const binary = path.resolve(process.argv[2]);
const logo = file('assets/icon.png');
const example = require('../../appearance.example.json');

async function step(page, id) {
  await page.locator('#steps [aria-controls="' + id + '"]').press('Enter');
  assert.equal(await page.locator('#steps [aria-current=step]').getAttribute('aria-controls'), id);
  assert.equal(await page.locator('#' + id + ' h2:focus').count(), 1);
}

async function download(page, expectedWarning = /make originals public/, button = 'download') {
  const previous = await page.locator('#steps [aria-current=step]').getAttribute('aria-controls');
  if (previous !== 'export') await step(page, 'export');
  let warning;
  const accept = dialog => {
    warning = dialog.message();
    return dialog.accept();
  };
  page.on('dialog', accept);
  const [result] = await Promise.all([
    page.waitForEvent('download'),
    page.locator('#' + button).press('Enter'),
  ]);
  page.off('dialog', accept);
  if (expectedWarning) assert.match(warning, expectedWarning);
  else assert.equal(warning, undefined);
  assert.equal(result.suggestedFilename(), button === 'download' ? 'appearance.json' : 'darkroom-studio.json');
  if (previous !== 'export') await step(page, previous);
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
      text: css('body').color, glass: css('body').getPropertyValue('--glow').trim(),
      wash: css('.ambient').backgroundImage,
      effect: document.querySelector('.ambient').dataset.background,
      layers: [...document.querySelectorAll('.blob')].map(node => {
        const style = getComputedStyle(node);
        return [style.animationName, style.backgroundImage, style.backgroundColor, style.maskImage];
      }),
      layout: document.querySelector('.book').classList[1] ?? 'fauna',
      gap: css('.book').gap, radius: css('.book img').borderRadius,
      logo: document.querySelector('.brand__logo:not([hidden])') ? css('.brand__logo').width : null,
    };
  });
}

async function checkMotion(doc, effect) {
  const moving = effect !== 'still';
  const pause = doc.getByRole('checkbox', { name: 'Pause background motion' });
  const layers = doc.locator('.ambient .blob');
  const states = () => layers.evaluateAll(nodes => nodes.map(node => getComputedStyle(node))
    .filter(style => style.animationName !== 'none').map(style => style.animationPlayState));
  const count = moving ? (['ambient', 'cloudy-storm'].includes(effect) ? 3 : 2) : 0;
  assert.equal(await pause.isVisible(), moving);
  assert.deepEqual(await states(), Array(count).fill('running'));
  assert.ok(await doc.locator('.ambient').evaluate(node =>
    node.clientWidth === document.documentElement.clientWidth && node.clientHeight === innerHeight &&
    document.documentElement.scrollWidth <= innerWidth && getComputedStyle(node).pointerEvents === 'none'));
  if (!moving) return;
  await pause.press('Space');
  assert.deepEqual(await states(), Array(count).fill('paused'));
  await pause.press('Space');
  assert.deepEqual(await states(), Array(count).fill('running'));
  await doc.page().emulateMedia({ reducedMotion: 'reduce' });
  assert.deepEqual(await states(), []);
  assert.ok(await pause.isHidden());
  if (effect === 'cloudy-storm') {
    assert.ok(await layers.last().isHidden());
    assert.ok(await layers.first().isVisible());
  }
  await doc.page().emulateMedia({ reducedMotion: 'no-preference' });
}

async function checkBackgrounds(browser, page, load) {
  const preview = await load();
  await step(page, 'style');
  const picker = page.locator('#background');
  assert.equal(await picker.inputValue(), 'ambient');
  const snapshot = async device => {
    await page.locator('#' + device).click();
    return [...await preview.evaluate(() => [innerWidth, innerHeight]), await inspect(preview)];
  };
  for (const background of ['still', 'aurora', 'starfield', 'rain', 'ambient']) {
    await picker.selectOption(background);
    await checkMotion(preview, background);
    const desktop = await snapshot('desktop');
    const mobile = await snapshot('mobile');
    assert.equal(mobile[2].effect, background);
    const json = await download(page);
    assert.deepEqual(JSON.parse(json), { background });
    await renderer(browser, json, desktop, mobile);
  }
}

async function renderer(browser, json, desktop, mobile, copies, setup) {
  const cwd = await fs.mkdtemp(path.join(os.tmpdir(), 'roundtrip-'));
  try {
    await fs.writeFile(path.join(cwd, 'appearance.json'), json);
    const env = { CONFIG_DIR: cwd, PORT: '0', NO_COLOR: '1', ENCODE_CONCURRENCY: '1', ...setup };
    if (process.argv.includes('--backgrounds-only') || process.argv.includes('--themes-only')) env.GALLERIES = 'featured';
    if (copies) {
      if (copies.png) {
        const missing = spawnSync(binary, ['check'], { cwd, env, encoding: 'utf8' });
        assert.notEqual(missing.status, 0);
        assert.match(missing.stderr, /requires watermark.png/);
        await fs.writeFile(path.join(cwd, 'watermark.png'), copies.png.buffer);
      }
      const dir = path.join(cwd, 'photos/featured');
      await fs.mkdir(dir, { recursive: true });
      await fs.writeFile(path.join(dir, 'black.png'), copies.photo.buffer);
      if (copies.manualText) {
        env.GALLERIES = 'featured,urban,film';
        for (const id of ['film', 'urban']) {
          const folder = path.join(cwd, 'photos', id);
          await fs.mkdir(folder);
          await fs.writeFile(path.join(folder, 'black.png'), copies.photo.buffer);
        }
      }
      if (copies.cover) {
        env.GALLERIES = 'people,featured';
        await fs.writeFile(path.join(dir, 'cover.png'), copies.cover.buffer);
      }
    } else if (desktop[2].logo) await fs.copyFile(logo, path.join(cwd, 'logo.png'));
    const child = spawn(binary, [], { cwd, env, stdio: ['ignore', 'ignore', 'pipe'] });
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
      const base = 'http://127.0.0.1:' + port;
      if (copies) {
        await checkProtectedCopy(browser, base, copies);
        if (copies.cover) {
          const page = await browser.newPage({ javaScriptEnabled: false });
          await page.goto(base);
          const tiles = page.locator('.roll .ph img');
          assert.equal(await tiles.count(), 2);
          const [text] = JSON.parse(json).photoText;
          assert.equal(await tiles.last().getAttribute('alt'), text.alt);
          assert.equal(await page.locator('.roll figcaption').textContent(), text.caption);
          assert.ok((await page.locator('.shot').last().textContent()).includes(text.description));
          for (const selector of ['.roll .ph img', '.shot picture img']) {
            assert.deepEqual(await page.locator(selector).evaluateAll(images =>
              images.map(image => new URL(image.src).pathname.split('/').pop())), ['cover.png', 'black.png']);
          }
          await page.goto(base + '/sitemap');
          const link = page.locator('.cover').first();
          assert.equal(await link.getAttribute('href'), '/featured');
          assert.match(await link.locator('img').getAttribute('src'), /^\/images\/featured\/black\.png\?/);
          assert.equal(await link.locator('img').evaluate(img => getComputedStyle(img).objectPosition), '0% 99%');
          await page.close();
        }
        return;
      }
      for (const [width, height, expected] of [desktop, mobile]) {
        const page = await browser.newPage({ viewport: { width, height }, javaScriptEnabled: false });
        const remote = [];
        page.on('request', request => {
          if (/^https?:/.test(request.url()) && new URL(request.url()).origin !== base) remote.push(request.url());
        });
        await page.goto(base + '/featured');
        assert.deepEqual(await inspect(page), expected);
        if (JSON.parse(json).background) {
          await checkMotion(page.mainFrame(), expected.effect);
          const menu = page.locator('button.menu');
          if (await menu.isVisible()) await menu.press('Enter');
          const currentLink = page.locator('.site-header .nav__link[aria-current]:visible');
          await currentLink.focus();
          assert.equal(await page.locator('.nav__link:focus').count(), 1);
          if (await menu.isVisible()) await currentLink.press('Escape');
          await page.locator('#tile-1').click();
          await page.locator('.viewer').waitFor();
          assert.ok(await page.locator('.ambient').isHidden());
          assert.ok(await page.locator('.motion-toggle').isHidden());
          await page.locator('.shot:target .close').click();
          await page.locator('.ambient').waitFor();
        }
        if (setup) {
          assert.equal(await page.locator('.brand__name').textContent(), setup.SITE_NAME);
          assert.equal(await page.locator('.brand__slogan').textContent(), setup.SITE_SLOGAN);
          assert.equal((await page.request.get(base + '/film')).status(), 200);
          assert.equal((await page.request.get(base + '/urban')).status(), 404);
        }
        assert.equal((await page.request.get(base + '/appearance.html')).status(), 404);
        assert.deepEqual(remote, []);
        await page.close();
      }
      if (desktop[2].effect === 'aurora') {
        const page = await browser.newPage();
        await page.goto(base + '/featured');
        await page.locator('#tile-1').click();
        await page.locator('.shot:target .exhibit').click();
        await page.locator('.viewer.exhibition').waitFor();
        assert.ok(await page.locator('.ambient').isHidden());
        assert.ok(await page.locator('.motion-toggle').isHidden());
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

async function checkProtectedCopy(browser, base, { cover, png, manualText }) {
  const page = await browser.newPage();
  // Protected originals return 404 until a display WebP is ready.
  async function ready(filename, gallery = 'featured') {
    const url = base + '/images/' + gallery + '/' + filename + '?original';
    let response = await page.request.get(url);
    for (let attempt = 0; response.status() === 404 && attempt < 120; attempt++) {
      await new Promise(resolve => setTimeout(resolve, 250));
      response = await page.request.get(url);
    }
    assert.equal(response.status(), 200);
    assert.equal(response.headers()['content-type'], 'image/webp');
    return response;
  }
  if (cover) await ready('cover.png');
  const response = await ready('black.png');
  if (manualText) {
    await ready('black.png', 'film');
    await ready('black.png', 'urban');
    await page.goto(base + '/sitemap');
    assert.deepEqual(await page.locator('.cover').evaluateAll(links =>
      links.map(link => link.getAttribute('href'))), ['/film', '/featured', '/urban']);
    await page.goto(base + '/urban');
    assert.equal(await page.locator('figcaption').textContent(), manualText.caption);
    assert.equal(await page.locator('.legend p[tabindex="0"] .copyright').textContent(),
      'Copyright · ' + manualText.copyright);
    await page.goto(base + '/film');
    assert.equal(await page.locator('.legend .copyright').count(), 0);
  }
  const [inside, outside, corner] = await page.evaluate(async src => {
    const image = new Image();
    image.src = src;
    await image.decode();
    const canvas = document.createElement('canvas');
    canvas.width = 600;
    canvas.height = 400;
    const ctx = canvas.getContext('2d');
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
    return [180, 130, 20].map(x => ctx.getImageData(x, 200, 1, 1).data[0]);
  }, 'data:image/webp;base64,' + (await response.body()).toString('base64'));
  // A 50% wide, half-transparent white PNG at 50% opacity over black.
  assert.ok(Math.abs(inside - (png ? 64 : 0)) < 10 && outside < 10 && corner < 10, [inside, outside, corner]);
  await page.close();
}

function makePhoto(page) {
  return async (colour, width, height) => {
    const data = await page.evaluate(([fill, w, h]) => {
      const canvas = document.createElement('canvas');
      canvas.width = w;
      canvas.height = h;
      const ctx = canvas.getContext('2d');
      ctx.fillStyle = fill;
      ctx.fillRect(0, 0, w, h);
      return canvas.toDataURL().split(',')[1];
    }, [colour, width, height]);
    return { name: colour + '.png', mimeType: 'image/png', buffer: Buffer.from(data, 'base64') };
  };
}

async function checkAutomatic(browser, page, preview) {
  await step(page, 'style');
  await page.locator('input[value=auto]').press('Space');
  const auto = await download(page);
  assert.deepEqual(JSON.parse(auto), { theme: 'auto' });
  await page.locator('#settings').setInputFiles({
    name: 'auto.json', mimeType: 'application/json', buffer: Buffer.from('{"theme":" Auto "}'),
  });
  await page.getByText(/Imported appearance/).waitFor();
  assert.equal(await download(page), auto);
  const sample = await inspect(preview);
  assert.notEqual(sample.background, 'rgb(6, 6, 8)');
  const photo = makePhoto(page);
  const pictures = page.locator('#pictures');
  await pictures.setInputFiles([
    await photo('blue', 32, 16), await photo('red', 48, 32), await photo('green', 48, 32),
  ]);
  await preview.waitForFunction(() => getComputedStyle(document.body).backgroundColor === 'rgb(24, 8, 8)');
  assert.equal((await inspect(preview)).accent, 'rgb(238, 190, 190)');
  assert.equal(await download(page), auto);
  await pictures.setInputFiles(await photo('gray', 16, 32));
  await preview.waitForFunction(() => getComputedStyle(document.body).backgroundColor === 'rgb(6, 6, 8)');
  await page.locator('#mobile').click();
  const mobile = await inspect(preview);
  assert.equal(mobile.accent, 'rgb(224, 224, 229)');
  await page.locator('#desktop').click();
  const desktop = await inspect(preview);
  // The server's placeholder gallery has no WebP cover. It must match the
  // same neutral colours as the local grey photograph, including the accent.
  await renderer(browser, auto, [1120, 800, desktop], [390, 780, mobile]);
}

const protectedFile = {
  watermarkPosition: 'top-left', watermarkSize: 20, watermarkOpacity: 50, protectOriginals: true,
};

function importSettings(page, data) {
  return page.locator('#settings').setInputFiles({
    name: 'appearance.json', mimeType: 'application/json', buffer: Buffer.from(JSON.stringify(data)),
  });
}

async function dismissWarning(page, action) {
  const [message] = await Promise.all([
    page.waitForEvent('dialog').then(async dialog => {
      await dialog.dismiss();
      return dialog.message();
    }),
    action(),
  ]);
  assert.match(message, /make originals public/);
  assert.match(message, /PROTECT_ORIGINALS=true/);
}

async function checkWatermark(browser, page, load) {
  await page.setViewportSize({ width: 1440, height: 960 });
  const preview = await load();
  await step(page, 'protect');
  const layer = preview.locator('.watermark').first();
  assert.ok(await layer.isHidden());
  await page.locator('#showWatermark').press('Space');
  assert.match(await layer.evaluate(el => el.style.backgroundImage), /data:image\/png/);
  assert.deepEqual(JSON.parse(await download(page)), {});

  await importSettings(page, { ...protectedFile, watermarkPosition: ' TOP-LEFT ' });
  await page.getByText(/Imported appearance/).waitFor();
  await step(page, 'style');
  await page.locator('[value=forest]').press('Space');
  await step(page, 'protect');
  const edited = { ...protectedFile, theme: 'forest' };
  assert.deepEqual(JSON.parse(await download(page, null)), edited);
  const protection = page.locator('#protectOriginals');
  await dismissWarning(page, () => protection.selectOption('false'));
  assert.equal(await protection.inputValue(), 'true');
  for (const replacement of [{ theme: 'ember' }, { protectOriginals: false }]) {
    await dismissWarning(page, () => importSettings(page, replacement));
    await page.getByText(/Import cancelled/).waitFor();
    assert.equal(await protection.inputValue(), 'true');
  }
  for (const invalid of [
    { watermarkPosition: 'left' }, { watermarkSize: 4 }, { watermarkSize: 51 },
    { watermarkOpacity: 0 }, { watermarkOpacity: 101 }, { watermarkOpacity: 1.5 },
    { protectOriginals: 'true' }, { protectOriginals: null }, { protectOriginals: 1 },
    { protectOriginals: 'false' }, { protectOriginals: 'unmarkd' }, { protectOriginals: 'inherit' },
  ]) {
    await page.locator('#notice').evaluate(message => message.replaceChildren());
    await importSettings(page, invalid);
    await page.getByText(/Could not import/).waitFor();
    assert.equal(await protection.inputValue(), 'true');
  }
  assert.deepEqual(JSON.parse(await download(page, /last import failed/)), edited);
  await importSettings(page, edited);
  await page.getByText(/Imported appearance/).waitFor();
  const create = makePhoto(page);
  const photo = await create('black', 600, 400);
  const png = await create('rgba(255,255,255,0.5)', 80, 40);
  await page.locator('#pictures').setInputFiles(photo);
  await preview.locator('.book img[src^="blob:"]').waitFor();
  await page.locator('#watermark').setInputFiles(png);
  await page.getByText('Preview my watermark').waitFor();
  await preview.waitForFunction(() => document.querySelector('.watermark').style.backgroundImage.includes('blob:'));
  await page.locator('#watermark').setInputFiles(await create('transparent', 80, 40));
  await page.getByText(/Choose a visible, still PNG/).waitFor();
  assert.match(await layer.evaluate(el => el.style.backgroundImage), /blob:/);

  const geometry = () => layer.evaluate(el => {
    const tile = el.parentElement.getBoundingClientRect();
    const box = el.getBoundingClientRect();
    return [
      Math.round(600 * (box.left - tile.left) / tile.width),
      Math.round(400 * (box.top - tile.top) / tile.height),
      Math.round(600 * box.width / tile.width), Math.round(400 * box.height / tile.height),
      getComputedStyle(el).opacity,
    ];
  });
  for (const [position, x, y] of [
    ['top-left', 12, 12], ['top-right', 468, 12], ['bottom-right', 468, 328],
    ['bottom-left', 12, 328], ['center', 240, 170],
  ]) {
    await page.locator('#watermarkPosition').selectOption(position);
    assert.deepEqual(await geometry(), [x, y, 120, 60, '0.5']);
  }
  await page.locator('#watermarkSize').press('End');
  await page.locator('#watermarkOpacity').press('Home');
  assert.deepEqual(await geometry(), [150, 125, 300, 150, '0.01']);
  await page.locator('#watermarkOpacity').press('End');
  assert.deepEqual(await geometry(), [150, 125, 300, 150, '1']);
  await page.locator('#watermarkOpacity').fill('50');
  await page.setViewportSize({ width: 320, height: 740 });
  await page.locator('#mobile').click();
  assert.deepEqual(await geometry(), [150, 125, 300, 150, '0.5']);
  assert.ok(await page.evaluate(() => {
    const frame = document.querySelector('iframe');
    const screen = document.querySelector('.screen').getBoundingClientRect();
    const layer = frame.contentDocument.querySelector('.watermark').getBoundingClientRect();
    const box = frame.getBoundingClientRect();
    const y = box.top + (layer.top + layer.height / 2) * box.width / frame.offsetWidth;
    return y >= screen.top && y <= screen.bottom;
  }));
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.locator('#watermark').setInputFiles(await create('white', 40, 80));
  await preview.waitForFunction(() => {
    const layer = document.querySelector('.watermark');
    return layer.style.height === '50%';
  });
  assert.deepEqual(await geometry(), [250, 100, 100, 200, '0.5']);
  await page.locator('#useSample').click();
  assert.match(await layer.evaluate(el => el.style.backgroundImage), /data:image\/png/);
  await page.locator('#watermark').setInputFiles(png);
  await page.getByText('Preview my watermark').waitFor();
  const final = { ...edited, watermarkPosition: 'center', watermarkSize: 50 };
  const json = await download(page, null);
  assert.deepEqual(JSON.parse(json), final);
  assert.equal(await page.evaluate(() => localStorage.length), 0);
  await renderer(browser, json, null, null, { photo, png });
  await load();
  await step(page, 'protect');
  assert.ok(await page.locator('#useSample').isHidden());
  assert.equal(await protection.inputValue(), 'false');
  await importSettings(page, JSON.parse(json));
  await page.getByText(/Imported appearance/).waitFor();
  assert.equal(await download(page, null), json);
  await page.locator('#reset').click();
  const retained = { ...protectedFile, watermarkPosition: 'center', watermarkSize: 50 };
  assert.deepEqual(JSON.parse(await download(page, null)), retained);
  const unmarked = { ...retained, protectOriginals: 'unmarked' };
  page.once('dialog', dialog => dialog.dismiss());
  await importSettings(page, unmarked);
  await page.getByText(/Import cancelled/).waitFor();
  assert.equal(await protection.inputValue(), 'true');
  page.once('dialog', dialog => dialog.accept());
  await protection.selectOption('unmarked');
  assert.ok(await page.locator('#watermarkControls').isHidden());
  const downloadUnmarked = await download(page, null);
  assert.deepEqual(JSON.parse(downloadUnmarked), unmarked);
  await renderer(browser, downloadUnmarked, null, null, { photo });
  await importSettings(page, { ...unmarked, theme: 'forest' });
  await page.getByText(/Imported appearance/).waitFor();
  await dismissWarning(page, () => importSettings(page, {}));
  await page.getByText(/Import cancelled/).waitFor();
  await dismissWarning(page, () => protection.selectOption('false'));
  assert.equal(await protection.inputValue(), 'unmarked');
  await page.locator('#reset').click();
  assert.deepEqual(JSON.parse(await download(page, null)), unmarked);
  const reloaded = await load();
  await step(page, 'protect');
  await importSettings(page, JSON.parse(downloadUnmarked));
  await page.getByText(/Imported appearance/).waitFor();
  assert.ok(await reloaded.locator('.watermark').first().isHidden());
  assert.deepEqual(JSON.parse(await download(page, null)), unmarked);
  await protection.selectOption('true');
  assert.ok(await reloaded.locator('.watermark').first().isVisible());
  assert.deepEqual(JSON.parse(await download(page, null)), retained);
  page.once('dialog', dialog => dialog.accept());
  await importSettings(page, { protectOriginals: false });
  await page.getByText(/Imported appearance/).waitFor();
  assert.deepEqual(JSON.parse(await download(page)), { protectOriginals: false });
  await step(page, 'export');
  await dismissWarning(page, () => page.locator('#download').press('Enter'));
  await page.locator('#reset').click();
}

async function checkFocalPoints(page, expected) {
  const focus = name => page.getByRole('button', { name: 'Focal point for ' + name, exact: true });
  const target = page.locator('#focusTarget img');
  const crop = page.locator('#crop');
  const position = () => crop.evaluate(img => getComputedStyle(img).objectPosition);
  const apply = page.locator('#applyPoint');
  await focus('cover.png').tap();
  await target.evaluate(img => img.decode());
  assert.equal(await position(), '50% 50%');
  assert.ok(await page.locator('#focal').evaluate(el => el.scrollWidth <= el.clientWidth));
  const box = await target.boundingBox();
  await target.tap({ position: { x: box.width * .8, y: box.height * .2 } });
  const [x, y] = (await position()).split(' ').map(parseFloat);
  assert.ok(Math.abs(x - 80) < 2 && Math.abs(y - 20) < 2);
  assert.equal(await crop.evaluate(img => getComputedStyle(img).objectFit), 'cover');
  const preview = await crop.boundingBox();
  assert.ok(Math.abs(preview.width / preview.height - 1.5) < .03);
  await page.locator('#resetPoint').tap();
  assert.equal(await position(), '50% 50%');
  await apply.tap();

  await focus('black.png').press('Enter');
  await page.locator('#focusX').press('Home');
  await page.locator('#focusY').press('End');
  await page.keyboard.press('ArrowLeft');
  assert.equal(await position(), '0% 99%');
  await apply.press('Enter');
  assert.ok(await focus('black.png').evaluate(el => el === document.activeElement));
  expected.galleries[0].focalPoints = { 'black.png': [0, 99] };
  assert.deepEqual(JSON.parse(await download(page, null)), expected);
  await focus('black.png').click();
  await target.click();
  assert.notEqual(await position(), '0% 99%');
  await page.keyboard.press('Escape');
  await focus('black.png').press('Enter');
  assert.equal(await position(), '0% 99%');
  await page.locator('#cancelPoint').press('Enter');
}

async function checkImportedPoints(page, load) {
  await load();
  await step(page, 'galleries');
  const focalPoints = { 'first.jpg': [12, 34], 'second.jpg': [56, 78] };
  const expected = { protectOriginals: 'unmarked', galleries: [{ id: 'film', focalPoints }] };
  await importSettings(page, expected);
  await page.getByText(/Imported appearance/).waitFor();
  const buttons = page.locator('#missingPoints button');
  const second = buttons.nth(1);
  await second.press('Enter');
  await page.locator('#focusX').press('ArrowRight');
  await page.locator('#applyPoint').press('Enter');
  assert.ok(await second.evaluate(el => el === document.activeElement));
  focalPoints['second.jpg'] = [57, 78];
  assert.deepEqual(JSON.parse(await download(page, null)), expected);

  for (const fallback of [buttons.first(), page.locator('#chooseCovers')]) {
    await buttons.last().press('Enter');
    await page.locator('#resetPoint').press('Enter');
    await page.locator('#applyPoint').press('Enter');
    assert.ok(await fallback.evaluate(el => el === document.activeElement));
  }
}

async function checkFolders(page, load) {
  const preview = await load();
  await step(page, 'galleries');
  const expected = {
    ...protectedFile, useGalleryOrder: true,
    galleries: [{ id: 'film', layout: 'urban', cover: '10.png',
      photoOrder: ['missing.jpg', '10.png'], focalPoints: { '10.png': [12, 75] } }, { id: 'manual' }],
  };
  await importSettings(page, expected);
  await page.getByText(/Imported appearance/).waitFor();
  const status = page.locator('#folderStatus');
  const buttons = page.locator('#galleryList button');
  const names = () => page.locator('#covers .cover span').allTextContents();
  const live = () => page.evaluate(() => window.livePhotos.size);
  await page.evaluate(() => {
    window.livePhotos = new Set();
    const { createObjectURL, revokeObjectURL } = URL;
    URL.createObjectURL = file => {
      const url = createObjectURL(file);
      if (file instanceof File) window.livePhotos.add(url);
      return url;
    };
    URL.revokeObjectURL = url => {
      window.livePhotos.delete(url);
      revokeObjectURL(url);
    };
  });

  const image = await makePhoto(page)('red', 24, 12);
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'private-root-'));
  const long = 'a'.repeat(81);
  const suffix = name => '--' + createHash('sha256').update(name).digest('hex').slice(0, 16);
  try {
    for (const name of [
      'film/10.png', 'film/2.png', 'featured/2.png', 'fauna/one.PNG', 'Trip 10/x.png', 'Trip 2/x.png',
      'Street Photography/x.png', 'Street-Photography/x.png', '東京/x.png', long + '/x.png',
      'about/x.png', 'Contact/x.png', 'photo/x.png', 'System Volume Information/x.png',
      '.private/x.png', '_draft/x.png', '@eaDir/x.png', '#trash/x.png', '$backup/x.png',
      'film/.hidden.png', 'film/extra.svg', 'root.png', 'film/nested/x.png', 'only/nested/x.png',
      'Broken/bad.png',
    ]) {
      const destination = path.join(root, name);
      await fs.mkdir(path.dirname(destination), { recursive: true });
      await fs.writeFile(destination, name.startsWith('Broken') ? 'broken' : image.buffer);
    }
    const [picker] = await Promise.all([
      page.waitForEvent('filechooser'),
      page.getByRole('button', { name: 'Choose Photos folder' }).press('Enter'),
    ]);
    await picker.setFiles(root);
    await page.locator('#cancelFolder').waitFor({ state: 'hidden' });
    assert.match(await status.textContent(), /Local galleries: 9 · Photos: 10/);
    assert.deepEqual(await buttons.allTextContents(), [
      'film', 'manual', 'featured', 'fauna', long + ' · ' + 'a'.repeat(60) + suffix(long),
      'Street Photography · Street-Photography', 'Street-Photography · Street-Photography' + suffix('Street-Photography'),
      'Trip 2 · Trip-2', 'Trip 10 · Trip-10', '東京 · gallery' + suffix('東京'),
    ]);
    assert.equal(await page.locator('#publishing').inputValue(), '');
    assert.deepEqual(await names(), ['missing.jpg', '10.png', '2.png']);
    assert.equal(await live(), 2);
    assert.equal(await preview.locator('.urban img').count(), 2);
    assert.deepEqual(JSON.parse(await download(page, null)), expected);
    await buttons.nth(2).press('Enter');
    assert.equal(await live(), 1);
    await page.locator('#covers .cover').press('Enter');
    expected.galleries.push({ id: 'featured', cover: '2.png' });
    await buttons.first().press('Enter');
    assert.equal(await page.locator('#covers canvas').count(), 2);
    await page.locator('#covers .point.saved').press('Enter');
    assert.equal(await page.locator('#focusY').inputValue(), '75');
    assert.ok(await page.locator('#focusImages').isVisible());
    await page.locator('#cancelPoint').press('Enter');
    assert.deepEqual(JSON.parse(await download(page, null)), expected);

    // Drop API readers return batches, including a final empty batch.
    const drop = async (count, folder = 'Wildlife') => {
      await page.evaluate(([count, folder, bytes]) => {
        const dir = (name, children) => ({
          name, isDirectory: true,
          createReader: () => ({ readEntries: done => done(children.splice(0, 100)) }),
        });
        const files = Array.from({ length: count }, (_, i) => ({
          name: i + '.png', isFile: true,
          file(done) { done(new File([new Uint8Array(bytes)], this.name, { type: 'image/png' })); },
        }));
        const root = dir('Photos', [dir('about', files), dir(folder, [...files, dir('nested', files)])]);
        const event = new Event('drop', { cancelable: true });
        Object.defineProperty(event, 'dataTransfer', { value: { items: [{ webkitGetAsEntry: () => root }] } });
        document.querySelector('#folderDrop').dispatchEvent(event);
      }, [count, folder, [...image.buffer]]);
      await page.locator('#cancelFolder').waitFor({ state: 'hidden' });
    };
    await drop(0);
    assert.match(await status.textContent(), /unchanged/);
    await drop(2501);
    assert.match(await status.textContent(), /2,500/);
    await page.evaluate(() => Object.defineProperty(crypto.subtle, 'digest', {
      value: () => Promise.reject(), configurable: true,
    }));
    await drop(1, 'Street-Photography');
    assert.match(await status.textContent(), /IDs could not be verified/);
    await page.evaluate(() => delete crypto.subtle.digest);
    assert.equal(await live(), 2);
    await drop(101);
    assert.deepEqual(await buttons.allTextContents(), ['film', 'manual', 'featured', 'Wildlife']);
    assert.deepEqual(await names(), Array.from({ length: 101 }, (_, i) => i + '.png'));
    assert.equal(await live(), 3);
    assert.deepEqual(JSON.parse(await download(page, null)), expected);
    await page.locator('#earlier').press('Enter');
    expected.galleries.splice(2, 0, { id: 'Wildlife' });
    assert.deepEqual(JSON.parse(await download(page, null)), expected);
    await page.locator('#reset').press('Enter');
    assert.equal(await live(), 0);
    assert.equal(await buttons.count(), 0);
    assert.deepEqual(JSON.parse(await download(page, null)), protectedFile);
    assert.equal(await page.evaluate(() => localStorage.length + sessionStorage.length), 0);
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
}

async function checkPortfolio(page, load) {
  const quick = await load();
  const pictures = page.locator('#pictures');
  assert.match(await pictures.getAttribute('accept'), /image\/heic,image\/heif,.heic,.heif/);
  assert.match(await pictures.getAttribute('accept'), /image\/jxl,\.jxl/);
  const phone = { name: 'phone.HEIF', mimeType: 'image/heif', buffer: Buffer.from('damaged') };
  const previous = () => quick.locator('.book img').evaluateAll(images => images.map(image => image.src));
  const originals = await previous();
  assert.equal(originals.length, 3);
  const png = name => ({ name, mimeType: 'image/png', buffer: Buffer.from('damaged') });
  await pictures.setInputFiles([phone, png('a.png'), png('b.png'), png('c.png')]);
  await page.locator('#notice').filter({ hasText: /Choose one to three photos/ }).waitFor();
  assert.deepEqual(await previous(), originals);
  await pictures.setInputFiles(phone);
  await page.locator('#notice').filter({ hasText: /HEIC or HEIF.*server.*unchanged/ }).waitFor();
  await pictures.setInputFiles({ name: 'sky.JXL', mimeType: 'application/octet-stream', buffer: Buffer.from('damaged') });
  await page.locator('#notice').filter({ hasText: /JPEG XL.*server.*unchanged/ }).waitFor();
  assert.deepEqual(await previous(), originals);
  await pictures.setInputFiles([png('broken.png'), phone]);
  await page.locator('#notice').filter({ hasText: /Choose one to three photos/ }).waitFor();
  assert.deepEqual(await previous(), originals);
  const press = id => page.locator('#' + id).press('Enter');
  const full = page.frameLocator('#browseStage iframe');
  const open = async () => {
    await press('browse');
    await full.locator('.cover').first().waitFor();
  };
  const live = () => page.evaluate(() => window.localURLs.size);
  const choose = id => page.locator('#browseGallery').selectOption(id);
  const background = () => full.locator('body').evaluate(body => getComputedStyle(body).backgroundColor);
  const original = async (selector, width) => {
    const image = full.locator(selector);
    await image.waitFor();
    await image.evaluate(img => img.decode());
    assert.equal(await image.evaluate(img => img.naturalWidth), width);
  };
  const folder = async (replace = false) => {
    // Feed the picker handler a synthetic directory listing. This also
    // exercises engines without native directory automation.
    await page.evaluate(replace => {
      const files = [];
      function add(folder, name, width) {
        const canvas = document.createElement('canvas');
        canvas.width = width;
        canvas.height = 240;
        const context = canvas.getContext('2d');
        context.fillStyle = folder === 'featured' ? 'blue' : name === '4.png' ? 'red' : 'gray';
        context.fillRect(0, 0, width, 240);
        const bytes = width ? Uint8Array.from(atob(canvas.toDataURL().split(',')[1]), c => c.charCodeAt(0)) : 'bad';
        const file = new File([bytes], name, { type: 'image/png' });
        Object.defineProperty(file, 'webkitRelativePath', { value: 'Photos/' + folder + '/' + name });
        files.push(file);
      }
      add('featured', '1.png', replace ? 640 : 460);
      add('featured', 'broken.png', 0);
      add('featured', 'source.HEIC', 0);
      add('featured', 'source.jxl', 0);
      add('broken', 'bad.png', 0);
      add('featured/nested', 'hidden.png', 650);
      if (!replace) for (let i = 1; i <= 32; i++) add('film', i + '.png', 300 + i);
      Object.defineProperty(folderPicker, 'files', { configurable: true, value: files });
      folderPicker.onchange();
      delete folderPicker.files;
    }, replace);
    await page.locator('#cancelFolder').waitFor({ state: 'hidden' });
    assert.match(await page.locator('#folderStatus').textContent(), /damaged or unsupported.*HEIC or HEIF.*server/);
    assert.match(await page.locator('#folderStatus').textContent(), /JPEG XL.*server/);
    assert.doesNotMatch(await page.locator('#folderStatus').textContent(), /Unsupported formats skipped/);
  };
  await page.evaluate(() => {
    window.localURLs = new Set();
    const { createObjectURL, revokeObjectURL } = URL;
    URL.createObjectURL = file => {
      const url = createObjectURL(file.name === window.unavailableName && file instanceof File ? new Blob(['bad']) : file);
      if (file instanceof File) window.localURLs.add(url);
      return url;
    };
    URL.revokeObjectURL = url => {
      window.localURLs.delete(url);
      revokeObjectURL(url);
    };
  });
  assert.ok(await page.locator('#browse').isHidden());
  await page.locator('#siteName').fill('Winter');
  await page.locator('#siteSlogan').fill('Local work');
  await importSettings(page, {
    ...protectedFile, typography: 'gallery', theme: 'ocean', background: 'rain', gallerySpacing: 21, useGalleryOrder: true,
    galleries: [{ id: 'film', photoOrder: ['missing.png', '4.png'], focalPoints: { '4.png': [25, 75] } }],
  });
  await page.getByText(/Imported appearance/).waitFor();
  await step(page, 'galleries');
  await folder();
  assert.equal(await live(), 3);
  assert.equal(await quick.locator('.frame img').count(), 3);
  await page.locator('#layout').selectOption('urban');
  await page.locator('#covers .cover').nth(1).press('Enter');
  await page.locator('#covers .editText').last().press('Enter');
  assert.equal(await page.locator('#captionPhoto').evaluate(async img => {
    await img.decode();
    return img.naturalWidth;
  }), 332);
  await page.getByRole('textbox', { name: 'Title', exact: true }).fill('<b>Last</b>');
  await page.getByRole('textbox', { name: 'Description', exact: true }).fill('Winter light');
  await page.getByRole('textbox', { name: /Alt text/ }).fill('Snow on a roof');
  await page.getByRole('textbox', { name: 'Copyright' }).fill('2026 <Studio>');
  await press('applyText');
  const before = await download(page, null, 'downloadBundle');
  await open();
  assert.deepEqual(await full.locator('.cover > span:last-child').allTextContents(), ['film', 'featured']);
  await original('.cover:first-child img[src^="blob:"]', 304);
  assert.equal(await full.locator('.crop').first().evaluate(node => node.style.getPropertyValue('--x')), '25%');
  assert.equal(await full.locator('.brand__name').textContent(), 'Winter');
  assert.equal(await full.locator('.brand__slogan').textContent(), 'Local work');
  await full.locator('.cover').first().press('Enter');
  assert.equal(await full.locator('.urban .ph').count(), 32);
  assert.equal(await background(), 'rgb(5, 17, 29)');
  assert.equal(await full.locator('.ambient').getAttribute('data-background'), 'rain');
  assert.equal(await full.locator('.urban').evaluate(node => getComputedStyle(node).gap), '21px');
  await original('.urban .ph:first-child img[src^="blob:"] >> nth=0', 304);
  assert.ok(await live() <= 11);
  const last = full.locator('.urban .frame').last();
  assert.equal(await last.locator('img').getAttribute('src'), null);
  await last.scrollIntoViewIfNeeded();
  await last.locator('.watermark:not([hidden])').waitFor();
  await last.press('Enter');
  await original('.single img[src^="blob:"]', 332);
  assert.ok(await full.locator('.ambient').isHidden());
  assert.ok(await full.locator('.motion-toggle').isHidden());
  assert.equal(await full.locator('.single img').getAttribute('alt'), 'Snow on a roof');
  assert.equal(await full.locator('.single figcaption').textContent(),
    '<b>Last</b>\nWinter light\nCopyright · 2026 <Studio>');
  assert.equal(await full.locator('.single b').count(), 0);
  assert.equal(await live(), 4);
  await page.keyboard.press('ArrowRight');
  await original('.single img[src^="blob:"]', 304);
  await full.getByRole('button', { name: 'Previous' }).click();
  await original('.single img[src^="blob:"]', 332);
  // A decoded original can still collapse to zero inside a short viewport.
  for (const [width, height, device] of [
    [1440, 450, 'widePreview'], [1280, 360, 'widePreview'], [667, 320, 'phonePreview'],
  ]) {
    await page.setViewportSize({ width, height });
    await press(device);
    const bounds = await full.locator('.single').evaluate(async figure => {
      const image = figure.querySelector('img');
      await image.decode();
      const { width, height, bottom } = image.getBoundingClientRect();
      const caption = figure.querySelector('figcaption').getBoundingClientRect();
      return { width, height, bottom, captionTop: caption.top, captionHeight: caption.height, viewport: innerHeight };
    });
    assert.ok(bounds.viewport < height && bounds.width > 0 && bounds.height > 0 &&
      bounds.captionHeight > 0 && bounds.bottom <= bounds.captionTop + 1, JSON.stringify(bounds));
  }
  await page.setViewportSize({ width: 1440, height: 960 });
  await full.locator('.single button').first().press('Escape');
  assert.ok(await last.evaluate(node => node === node.ownerDocument.activeElement));
  await press('phonePreview');
  await page.evaluate(() => { window.unavailableName = '1.png'; });
  await choose('featured');
  await full.locator('.featured .unavailable').waitFor();
  await page.evaluate(() => { delete window.unavailableName; });
  await choose('');
  await choose('featured');
  await original('.featured img[src^="blob:"]', 460);
  assert.equal(await background(), 'rgb(5, 17, 29)');
  assert.equal(await full.locator('body').evaluate(node => node.ownerDocument.defaultView.innerWidth), 390);
  assert.equal(await full.locator('figcaption').count(), 0);
  await full.locator('.frame').tap();
  await original('.single img[src^="blob:"]', 460);
  await press('exitPreview');
  assert.equal(await page.locator('#browseStage iframe').count(), 0);
  assert.equal(await live(), 3);
  assert.equal(await page.locator('#editing').textContent(), 'Editing film');
  assert.equal(await download(page, null, 'downloadBundle'), before);
  await step(page, 'style');
  await page.locator('input[value=auto]').press('Space');
  await open();
  assert.equal(await background(), 'rgb(6, 6, 8)');
  await choose('film');
  assert.equal(await background(), 'rgb(24, 8, 8)');
  await choose('featured');
  assert.equal(await background(), 'rgb(8, 8, 24)');
  await full.locator('.frame').press('Enter');
  assert.equal(await background(), 'rgb(8, 8, 24)');
  await choose('film');
  assert.equal(await background(), 'rgb(24, 8, 8)');
  await choose('');
  assert.equal(await background(), 'rgb(6, 6, 8)');
  await press('exitPreview');
  await step(page, 'galleries');
  await page.setViewportSize({ width: 320, height: 740 });
  await open();
  await press('phonePreview');
  assert.ok(await page.locator('#fullPreview').evaluate(el => el.scrollWidth <= el.clientWidth));
  await full.locator('.cover').first().press('Escape');
  assert.equal(await page.locator('#browse:focus').count(), 1);
  await folder(true);
  await open();
  assert.equal(await full.locator('.cover').count(), 1);
  await original('.cover img[src^="blob:"]', 640);
  await page.locator('#exitPreview').tap();
  await page.locator('#fullPreview').waitFor({ state: 'hidden' });
  assert.equal(await live(), 1);
  await step(page, 'identity');
  await page.locator('#profiles summary').press('Enter');
  await page.locator('#profileName').fill('Winter');
  await press('saveProfile');
  await open();
  // Release an old decode after the settings replacement has closed the modal.
  await page.evaluate(() => {
    const view = document.querySelector('#browseStage iframe').contentWindow;
    const gate = new Promise(resolve => { window.resumePhoto = resolve; });
    view.HTMLImageElement.prototype.decode = function () {
      window.pendingPhoto = gate;
      return gate;
    };
  });
  await choose('featured');
  await page.waitForFunction(() => Boolean(window.pendingPhoto));
  page.once('dialog', dialog => dialog.accept());
  await page.evaluate(() => switchProfile('Winter'));
  await page.evaluate(() => { window.resumePhoto(); return window.pendingPhoto; });
  assert.equal(await page.locator('#browseStage iframe, #browseGallery option').count(), 0);
  assert.ok(await page.locator('#browse').isHidden());
  assert.equal(await live(), 0);
  assert.equal(await page.evaluate(() => localStorage.length + sessionStorage.length), 0);
  await page.setViewportSize({ width: 1440, height: 960 });
  await Promise.all([page.waitForEvent('download'), press('backupProfiles')]);
  await press('confirmBackup');
}

async function checkFolderEdits(page, load) {
  const preview = await load();
  await step(page, 'galleries');
  const original = { protectOriginals: 'unmarked', useGalleryOrder: true, galleries: [{ id: 'film' }] };
  const image = await makePhoto(page)('red', 24, 12);
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'local-galleries-'));
  const gallery = name => page.locator('#galleryList button').filter({ hasText: name });
  const scan = async () => {
    await page.locator('#photoFolder').setInputFiles(root);
    await page.locator('#covers canvas').waitFor();
    await gallery('urban').press('Enter');
  };
  try {
    for (const id of ['featured', 'urban']) {
      await fs.mkdir(path.join(root, id));
      await fs.writeFile(path.join(root, id, image.name), image.buffer);
    }
    await importSettings(page, original);
    await page.getByText(/Imported appearance/).waitFor();
    await scan();
    await step(page, 'style');
    await page.locator('#template').selectOption('Still waters');
    assert.equal((await inspect(preview)).layout, 'urban');
    await page.locator('#applyTemplate').press('Enter');
    assert.equal((await inspect(preview)).layout, 'urban');
    assert.deepEqual(JSON.parse(await download(page, null)), {
      ...original, typography: 'gallery', theme: 'ocean', gallerySpacing: 28, cornerRadius: 0,
      galleries: [{ id: 'film', layout: 'landscape' }],
    });
    await page.locator('#undoTemplate').press('Enter');
    await step(page, 'galleries');

    // Removing the last edit while a template is active leaves only its
    // layout. Undo must return this gallery to preview-only status.
    for (const [choose, clear] of [
      ['#covers .cover', '#clearCover'], ['#usePhotoOrder', '#clearPhotoOrder'],
    ]) {
      await page.locator(choose).press('Enter');
      await step(page, 'style');
      await page.locator('#template').selectOption('Still waters');
      await page.locator('#applyTemplate').press('Enter');
      assert.equal((await inspect(preview)).layout, 'landscape');
      await step(page, 'galleries');
      await page.locator(clear).press('Enter');
      await step(page, 'style');
      await page.locator('#undoTemplate').press('Enter');
      assert.deepEqual(JSON.parse(await download(page, null)), original);
      await page.locator('#template').selectOption('Field notes');
      assert.equal((await inspect(preview)).layout, 'urban');
      await step(page, 'galleries');
    }

    await page.locator('#layout').selectOption('people');
    await step(page, 'style');
    await page.locator('#samples').press('Enter');
    await step(page, 'galleries');
    assert.equal(await gallery('urban').getAttribute('aria-pressed'), 'true');
    assert.equal(await page.locator('#layout').inputValue(), 'people');
    assert.equal(await page.locator('#covers canvas').count(), 0);
    await page.locator('#layout').selectOption('');
    assert.deepEqual(JSON.parse(await download(page, null)), original);

    await importSettings(page, original);
    await page.getByText(/Imported appearance/).waitFor();
    await scan();
    await gallery('film').press('Enter');
    await page.locator('#forget').press('Enter');
    assert.equal(await page.locator('#useGalleryOrder').isChecked(), false);
    const protection = { protectOriginals: 'unmarked' };
    assert.deepEqual(JSON.parse(await download(page, null)), protection);

    await gallery('urban').press('Enter');
    await page.locator('#covers .cover').press('Enter');
    assert.deepEqual(JSON.parse(await download(page, null)), {
      ...protection, galleries: [{ id: 'urban', cover: image.name }],
    });
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
}

async function checkManualPhotoText(browser, page, load) {
  await load();
  await step(page, 'galleries');
  const initial = { protectOriginals: 'unmarked', useGalleryOrder: true, galleries: [{ id: 'film' }] };
  await importSettings(page, initial);
  await page.getByText(/Imported appearance/).waitFor();
  const input = page.locator('#galleryId');
  await input.fill('https://photos.example/urban');
  await page.locator('#textGallery').press('Enter');
  assert.ok(await page.locator('#chooseCovers:focus').count());
  const photo = await makePhoto(page)('black', 600, 400);
  const manualText = { gallery: 'urban', file: photo.name, caption: 'City lights', copyright: 'City studio' };
  const [picker] = await Promise.all([
    page.waitForEvent('filechooser'), page.locator('#chooseCovers').press('Enter'),
  ]);
  await picker.setFiles(photo);
  await page.locator('#covers .editText').press('Enter');
  await page.getByRole('textbox', { name: 'Title', exact: true }).fill(manualText.caption);
  await page.getByRole('textbox', { name: 'Copyright' }).fill(manualText.copyright);
  await page.locator('#applyText').press('Enter');
  const expected = { ...initial, photoText: [manualText] };
  const json = await download(page, null);
  assert.deepEqual(JSON.parse(json), expected);
  await importSettings(page, JSON.parse(json));
  await page.getByText(/Imported appearance/).waitFor();
  await page.locator('#galleryList button').filter({ hasText: 'urban' }).press('Space');
  await page.locator('#missingText button').press('Enter');
  assert.equal(await page.getByRole('textbox', { name: 'Title', exact: true }).inputValue(), manualText.caption);
  await page.locator('#applyText').press('Enter');
  const reopened = await download(page, null);
  assert.deepEqual(JSON.parse(reopened), expected);
  await renderer(browser, reopened, null, null, { photo, manualText });

  // Explicit Add still promotes a text-only preview to the saved gallery order.
  await input.fill('urban');
  await page.locator('#addGallery').press('Enter');
  assert.deepEqual(JSON.parse(await download(page, null)), {
    ...expected, galleries: [{ id: 'film' }, { id: 'urban' }],
  });
}

async function checkPhotoText(page, load) {
  const preview = await load();
  await step(page, 'galleries');
  const initial = { protectOriginals: 'unmarked', useGalleryOrder: true, galleries: [{ id: 'film' }] };
  await importSettings(page, initial);
  await page.getByText(/Imported appearance/).waitFor();
  const photo = await makePhoto(page)('red', 30, 20);
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'photo-text-'));
  const file = '雪 #1.png';
  const gallery = id => page.locator('#galleryList button').filter({ hasText: id });
  const open = () => page.locator('#covers .editText').press('Enter');
  const apply = () => page.locator('#applyText').press('Space');
  const title = page.getByRole('textbox', { name: 'Title', exact: true });
  const clear = page.getByRole('checkbox', { name: 'Description', exact: true });
  try {
    for (const id of ['featured', 'urban']) {
      await fs.mkdir(path.join(root, id));
      await fs.writeFile(path.join(root, id, file), photo.buffer);
    }
    await page.locator('#photoFolder').setInputFiles(root);
    await gallery('urban').press('Enter');
    await open();
    await title.fill('Discard me');
    await page.keyboard.press('Escape');
    assert.deepEqual(JSON.parse(await download(page, null)), initial);
    await open();
    await title.fill('雪'.repeat(6000));
    await apply();
    assert.match(await page.locator('#captionError').textContent(), /16 KiB/);
    const caption = '<img src=x> "Snow" & ice';
    await title.fill(caption);
    await clear.press('Space');
    assert.equal(await page.locator('#captionPreview img').count(), 0);
    await apply();
    assert.ok(await page.locator('#covers .editText.saved:focus').count());
    assert.equal(await preview.locator('figcaption').textContent(), caption);
    await gallery('featured').press('Space');
    assert.equal(await preview.locator('figcaption').count(), 0);
    await open();
    assert.equal(await title.inputValue(), '');
    await page.getByRole('textbox', { name: /Alt text/ }).fill('Snow on a branch');
    await apply();
    const expected = { ...initial, photoText: [
      { gallery: 'urban', file, caption, description: '' },
      { gallery: 'featured', file, alt: 'Snow on a branch' },
    ] };
    const json = await download(page, null);
    assert.deepEqual(JSON.parse(json), expected);
    await step(page, 'export');
    assert.equal(await page.locator('#reviewText li').count(), 2);
    await step(page, 'galleries');
    await importSettings(page, JSON.parse(json));
    await page.getByText(/Imported appearance/).waitFor();
    await gallery('urban').press('Enter');
    await page.locator('#missingText button').press('Enter');
    assert.equal(await title.inputValue(), caption);
    assert.ok(await clear.isChecked());
    await clear.press('Space');
    await apply();
    delete expected.photoText[0].description;
    assert.deepEqual(JSON.parse(await download(page, null)), expected);
    await page.locator('#pictures').setInputFiles({ ...photo, name: file });
    await page.locator('#covers canvas').waitFor();
    await open();
    await page.getByRole('checkbox', { name: 'Title', exact: true }).press('Space');
    await apply();
    expected.photoText.shift();
    assert.deepEqual(JSON.parse(await download(page, null)), expected);
    await gallery('featured').press('Enter');
    await page.locator('#forget').press('Enter');
    assert.deepEqual(JSON.parse(await download(page, null)), initial);
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
}

async function checkBulkText(page, load) {
  const preview = await load();
  await step(page, 'galleries');
  const film = { gallery: 'film', file: 'one.png', caption: 'Before', alt: 'Original', description: 'Keep' };
  const urban = { gallery: 'urban', file: film.file, copyright: 'Other gallery' };
  const initial = { ...protectedFile, photoText: [film, urban] };
  await importSettings(page, initial);
  await page.getByText(/Imported appearance/).waitFor();
  const photo = await makePhoto(page)('blue', 80, 40);
  await page.locator('#pictures').setInputFiles(
    [film.file, 'two.png', 'three.png'].map(name => ({ ...photo, name })));
  await page.locator('#covers canvas').nth(2).waitFor();
  const press = id => page.locator('#' + id).press('Enter');
  const rows = page.locator('#bulkPhotos li');
  const select = index => rows.nth(index).locator('input').press('Space');
  const shared = page.locator('#sharedFields');
  const credit = '© <b>Snow</b> & ice';
  const review = page.locator('#bulkReview');
  const error = page.locator('#bulkError');
  const exported = async () => JSON.parse(await download(page, null));
  await page.setViewportSize({ width: 320, height: 600 });
  await press('bulkText');
  assert.ok(await page.locator('#reviewBulk').isDisabled());
  await select(0);
  await select(1);
  assert.equal(await page.locator('#selectedCount').textContent(), '2 of 3 selected');
  await press('reviewBulk');
  assert.match(await error.textContent(), /at least one change/);
  await shared.getByRole('combobox', { name: 'Title' }).selectOption('Replace');
  await press('reviewBulk');
  assert.match(await error.textContent(), /Enter text/);
  const title = shared.getByRole('textbox', { name: 'New Title' });
  await title.fill('Bad\ttext');
  await press('reviewBulk');
  assert.match(await error.textContent(), /control/);
  await title.fill('雪'.repeat(2800));
  await press('reviewBulk');
  assert.match(await error.textContent(), /16 KiB/);
  await title.fill('Snow');
  await shared.getByRole('combobox', { name: 'Copyright' }).selectOption('Replace');
  await shared.getByRole('textbox', { name: 'New Copyright' }).fill(credit);
  await press('reviewBulk');
  assert.match(await review.textContent(), /Before.*Snow/s);
  assert.match(await review.textContent(), /No Studio alt text/);
  assert.equal(await review.locator('b').count(), 0);
  await press('backBulk');
  const alts = ['Snow on a roof', 'Snow on the ground'];
  for (const [index, text] of alts.entries()) {
    await rows.nth(index).locator('select').selectOption('Replace');
    await rows.nth(index).getByRole('textbox', { name: /Alt text for screen readers for/ }).fill(text);
  }
  await press('reviewBulk');
  assert.equal(await review.locator('li').count(), 2);
  assert.ok(await page.locator('#bulkEditor').evaluate(dialog => dialog.scrollWidth <= dialog.clientWidth));
  await page.keyboard.press('Escape');
  assert.deepEqual(await exported(), initial);
  await press('bulkText');
  assert.equal(await rows.locator(':checked').count(), 0);
  await page.locator('#selectPhotos').press('Space');
  await select(2);
  await shared.getByRole('combobox', { name: 'Title' }).selectOption('Clear');
  await shared.getByRole('combobox', { name: 'Copyright' }).selectOption('Replace');
  await shared.getByRole('textbox', { name: 'New Copyright' }).fill(credit);
  for (const [index, text] of alts.entries()) {
    await rows.nth(index).locator('select').selectOption('Replace');
    await rows.nth(index).locator('textarea').fill(text);
  }
  await press('reviewBulk');
  assert.match(await review.textContent(), /Original.*Snow on a roof/s);
  await press('applyBulk');
  assert.ok(await page.locator('#bulkText:focus').count());
  assert.deepEqual(await preview.locator('.ph img').evaluateAll(images => images.map(img => img.alt)),
    [...alts, 'Local preview photo']);
  assert.deepEqual(await preview.locator('figcaption').allTextContents(), Array(2).fill('Copyright · ' + credit));
  const expected = { ...initial, photoText: [
    { ...film, caption: '', copyright: credit, alt: alts[0] }, urban,
    { gallery: 'film', file: 'two.png', caption: '', copyright: credit, alt: alts[1] },
  ] };
  assert.deepEqual(await exported(), expected);
  assert.deepEqual(JSON.parse(await download(page, null, 'downloadBundle')).appearance, expected);
  await importSettings(page, expected);
  await page.getByText(/Imported appearance/).waitFor();
  await press('bulkText');
  assert.equal(await rows.count(), 2);
  await page.locator('#selectPhotos').press('Space');
  await shared.getByRole('combobox', { name: 'Copyright' }).selectOption('Use site text');
  await rows.first().locator('select').selectOption('Clear');
  await press('reviewBulk');
  await press('applyBulk');
  delete expected.photoText[0].copyright;
  delete expected.photoText[2].copyright;
  expected.photoText[0].alt = '';
  assert.deepEqual(await exported(), expected);
  await page.locator('#galleryList button').filter({ hasText: 'urban' }).press('Enter');
  await press('bulkText');
  assert.equal(await rows.count(), 1);
  await press('cancelBulk');
  await page.setViewportSize({ width: 1440, height: 960 });
  for (const copyright of [null, 42, 'invalid\tcredit', '雪'.repeat(6000)]) {
    await page.locator('#notice').evaluate(node => node.replaceChildren());
    await importSettings(page, { photoText: [{ ...film, copyright }] });
    await page.getByText(/Could not import/).waitFor();
  }
  assert.deepEqual(JSON.parse(await download(page, /last import failed/)), expected);
  assert.deepEqual(await page.evaluate(() => [localStorage.length, sessionStorage.length]), [0, 0]);
}

async function checkOrganiser(browser, page, load) {
  const preview = await load();
  await step(page, 'galleries');
  const initial = { ...protectedFile, theme: 'auto', watermarkSize: 50, watermarkPosition: 'center' };
  await importSettings(page, initial);
  await page.getByText(/Imported appearance/).waitFor();
  await page.locator('#organiser summary').press('Enter');
  const input = page.locator('#galleryId');
  await input.fill('https://photos.example');
  await input.press('Enter');
  assert.equal(await page.locator('#galleryList button').count(), 0);
  for (const value of ['people', 'https://photos.example/featured?private#photo-id']) {
    await input.fill(value);
    await input.press('Enter');
  }
  assert.equal(await page.locator('#useGalleryOrder').isChecked(), false);
  await page.locator('#earlier').press('Enter');
  assert.deepEqual(await page.locator('#galleryList button').allTextContents(), ['featured', 'people']);
  assert.equal(await page.locator('#useGalleryOrder').isChecked(), true);
  const create = makePhoto(page);
  const photo = await create('black', 600, 400);
  const cover = { ...await create('red', 300, 400), name: 'cover.png' };
  const files = [photo, cover, await create('blue', 300, 200), await create('green', 240, 200)];
  await page.locator('#pictures').setInputFiles(files);
  const rows = page.locator('#covers li');
  await rows.nth(3).locator('canvas').waitFor();
  assert.equal((await inspect(preview)).background, 'rgb(24, 8, 8)');
  await page.locator('#covers .cover').first().press('Space');
  assert.equal((await inspect(preview)).background, 'rgb(6, 6, 8)');
  for (const name of ['featured', 'people', 'landscape', 'fauna', 'urban', 'film']) {
    await page.locator('#layout').selectOption(name);
    const tiles = preview.locator(name === 'film' ? '.roll .ph' : '.book.' + name + ' .ph');
    assert.equal(await tiles.count(), 3);
    assert.ok(await tiles.evaluateAll(list => list.every(tile => tile.offsetWidth > 0)));
  }
  await page.setViewportSize({ width: 320, height: 740 });
  await page.locator('#mobile').click();
  assert.equal(await preview.evaluate(() => innerWidth), 390);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert.ok(await preview.locator('.strip .watermark').first().isVisible());
  const expected = { ...initial, useGalleryOrder: true,
    galleries: [{ id: 'featured', layout: 'film', cover: 'black.png' }, { id: 'people' }] };
  assert.deepEqual(JSON.parse(await download(page, null)), expected);
  await checkFocalPoints(page, expected);
  const text = { gallery: 'featured', file: 'black.png', caption: 'Night & <sky>',
    description: 'Moon over the hill', alt: 'A silver crescent above a hill' };
  await rows.first().locator('.editText').tap();
  for (const [field, label] of [['caption', 'Title'], ['description', 'Description'], ['alt', 'Alt text for screen readers']]) {
    await page.getByRole('textbox', { name: label, exact: true }).fill(text[field]);
  }
  assert.ok(await page.locator('#captionEditor').evaluate(dialog => dialog.scrollWidth <= dialog.clientWidth));
  await page.locator('#applyText').tap();
  assert.equal(await preview.locator('.ph img').first().getAttribute('alt'), text.alt);
  expected.photoText = [text];
  const names = () => rows.locator('.cover span').allTextContents();
  const ratios = () => preview.locator('.strip .ph').evaluateAll(tiles =>
    tiles.map(tile => Number(tile.style.getPropertyValue('--r'))));
  const move = label => page.getByRole('button', { name: 'Move ' + label, exact: true });
  assert.ok(await move('black.png up').isDisabled());
  await move('cover.png up').press('Enter');
  assert.ok(await move('cover.png down').evaluate(button => button === document.activeElement));
  assert.match(await page.locator('#orderStatus').textContent(), /cover.png · 1 of 4/);
  await move('green.png up').tap();
  assert.deepEqual(await ratios(), [.75, 1.5, 1.2]);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.locator('#desktop').click();
  if (browser.browserType() === chromium) {
    await rows.nth(1).evaluate(row => row.scrollIntoView({ block: 'center' }));
    await rows.nth(2).dragTo(rows.first());
  } else {
    await move('green.png up').press('Space');
    await move('green.png up').press('Space');
  }
  assert.deepEqual(await ratios(), [1.2, .75, 1.5]);
  expected.galleries[0].photoOrder = ['green.png', 'cover.png', 'black.png', 'blue.png'];
  assert.deepEqual(await names(), expected.galleries[0].photoOrder);
  const json = await download(page, null);
  assert.deepEqual(JSON.parse(json), expected);
  assert.equal(await page.evaluate(() => localStorage.length), 0);
  await renderer(browser, json, null, null, { photo, cover, png: await create('rgba(255,255,255,0.5)', 80, 40) });
  await page.locator('#clearCover').press('Enter');
  await page.locator('#forget').press('Enter');
  await importSettings(page, expected);
  await page.getByText(/Imported appearance/).waitFor();
  assert.equal(await page.locator('#layout').inputValue(), 'film');
  assert.match(await page.locator('#currentCover').textContent(), /black\.png/);
  assert.deepEqual(await names(), expected.galleries[0].photoOrder);
  assert.equal(await rows.locator('canvas').count(), 0);
  await rows.nth(2).locator('.point').click();
  assert.ok(await page.locator('#focusImages').isHidden());
  assert.equal(await page.locator('#focusY').inputValue(), '99');
  await page.locator('#cancelPoint').click();
  assert.deepEqual(JSON.parse(await download(page, null)), expected);
  await page.locator('#pictures').setInputFiles([photo, cover]);
  await rows.nth(1).locator('canvas').waitFor();
  assert.deepEqual(await ratios(), [.75, 1.5]);
  await page.locator('#pictures').setInputFiles([photo, photo]);
  await page.getByText(/distinct, visible filenames/).waitFor();
  assert.deepEqual(await ratios(), [.75, 1.5]);
  await page.locator('#galleryList button').last().click();
  assert.deepEqual(await names(), []);
  await page.locator('#pictures').setInputFiles([cover]);
  await rows.first().locator('canvas').waitFor();
  await page.locator('#usePhotoOrder').press('Enter');
  const second = JSON.parse(await download(page, null));
  assert.deepEqual(second.galleries[1], { id: 'people', photoOrder: ['cover.png'] });
  assert.deepEqual(second.galleries[0], expected.galleries[0]);
  await page.locator('#clearPhotoOrder').press('Space');
  assert.deepEqual(JSON.parse(await download(page, null)), expected);
  await page.locator('#galleryList button').first().click();
  await page.locator('#clearPhotoOrder').click();
  delete expected.galleries[0].photoOrder;
  assert.deepEqual(await names(), ['black.png', 'cover.png']);
  await step(page, 'style');
  await page.locator('#samples').click();
  await step(page, 'galleries');
  assert.deepEqual(await names(), []);
  assert.deepEqual(JSON.parse(await download(page, null)), expected);
  await page.locator('#missingPoints button').click();
  await page.locator('#resetPoint').click();
  await page.locator('#applyPoint').click();
  delete expected.galleries[0].focalPoints;
  assert.deepEqual(JSON.parse(await download(page, null)), expected);
  for (const invalid of [
    '{"photoText":[["film","a.jpg","Title","Description","Alt"]]}',
    '{"photoText":[{"gallery":"film","file":"../a.jpg","alt":"x"}]}',
    '{"photoText":[{"gallery":"film","file":"a.jpg","alt":null}]}',
    '{"photoText":[{"gallery":"film","file":"a.jpg","alt":"x","alt":"y"}]}',
    '{"photoText":[{"gallery":"film","file":"a.jpg","alt":"x"},{"gallery":"film","file":"a.jpg","alt":"y"}]}',
    '{"photoText":[{"gallery":"film","file":"a.jpg","caption":"\\ud800"}]}',
    '{"galleries":[{"id":"film","id":"urban"}]}',
    '{"galleries":[{"id":"featured","cover":"../private.jpg"}]}',
    '{"galleries":[{"id":"featured","photoOrder":["../private.jpg"]}]}',
    '{"galleries":[{"id":"featured","photoOrder":["a.jpg","a.jpg"]}]}',
    '{"galleries":[{"id":"featured","photoOrder":null}]}',
    '{"galleries":[{"id":"featured","photoOrder":[false]}]}',
    '{"galleries":[{"id":"featured","photoOrder":[".hidden.jpg"]}]}',
    '{"galleries":[{"id":"featured","focalPoints":{"../private.jpg":[0,50]}}]}',
    '{"galleries":[{"id":"featured","focalPoints":{"a.jpg":[0,1],"a.jpg":[2,3]}}]}',
    '{"galleries":[{"id":"featured","focalPoints":{"a.jpg":[0,101]}}]}',
    '{"galleries":[{"id":"featured","focalPoints":{"a.jpg":[1.1,2]}}]}',
    '{"galleries":[{"id":"featured","focalPoints":{"a.jpg":[1]}}]}',
    '{"galleries":[{"id":"featured","focalPoints":{"a.jpg":["0",2]}}]}',
    '{"galleries":[{"id":"featured","focalPoints":[]}]}',
    '{"galleries":[{"id":"featured","focalPoints":null}]}',
    '{"galleries":[{"id":"featured","layout":"other"}]}',
    '{"galleries":[{"id":"featured"},{"id":"featured"}]}',
  ]) {
    await page.locator('#notice').evaluate(message => message.replaceChildren());
    await page.locator('#settings').setInputFiles({
      name: 'bad.json', mimeType: 'application/json', buffer: Buffer.from(invalid),
    });
    await page.getByText(/Could not import/).waitFor();
  }
  assert.deepEqual(JSON.parse(await download(page, /last import failed/)), expected);
  await page.locator('#reset').press('Enter');
  assert.equal(await page.locator('#protectOriginals').inputValue(), 'true');
  assert.equal(await page.locator('#galleryList button').count(), 0);
}

async function checkStudio(page, load) {
  const preview = await load();
  const values = () => page.locator('#unraid input').evaluateAll(inputs =>
    Object.fromEntries(inputs.map(input => [input.id, input.value])));
  const advance = async id => {
    await page.locator('#next').press('Enter');
    assert.equal(await page.locator('#' + id + ' h2:focus').count(), 1);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  };
  await page.locator('#goExport').press('Enter');
  assert.deepEqual(await values(), {});
  await step(page, 'identity');
  const setup = {
    SITE_NAME: 'Alex & Jo <studio>',
    SITE_SLOGAN: 'Light "at sea" · Montréal',
    GALLERIES: 'featured,film',
  };
  await page.locator('#siteName').fill('  ' + setup.SITE_NAME + '  ');
  await page.locator('#siteSlogan').fill(setup.SITE_SLOGAN);
  assert.equal(await preview.locator('.brand__name').textContent(), setup.SITE_NAME);
  assert.equal(await preview.locator('.brand__slogan').textContent(), setup.SITE_SLOGAN);
  await advance('galleries');
  await page.locator('#publishing').selectOption('builtins');
  await step(page, 'export');
  assert.equal(await page.locator('#GALLERIES').count(), 0);
  assert.match(await page.locator('#unraid').textContent(), /choose at least one folder/);
  await step(page, 'galleries');
  await page.locator('#folders [value=film]').press('Space');
  assert.equal(await preview.locator('.roll .ph').count(), 3);
  await page.locator('#folders [value=featured]').press('Space');
  assert.equal(await preview.locator('.book.featured .ph').count(), 3);
  await advance('style');
  await page.locator('#name').fill('Trial only');
  assert.equal(await preview.locator('.brand__name').textContent(), 'Trial only');
  await page.locator('[value=ocean]').press('Space');
  await advance('protect');
  await page.locator('#protectOriginals').selectOption('unmarked');
  await advance('export');
  assert.equal(await preview.locator('.brand__name').textContent(), setup.SITE_NAME);
  const exported = await values();
  assert.deepEqual(exported, setup);
  await page.locator('#SITE_NAME').focus();
  assert.equal(await page.locator('#SITE_NAME').evaluate(input =>
    input.readOnly && input.value.slice(input.selectionStart, input.selectionEnd)), setup.SITE_NAME);
  const json = await download(page, null);
  assert.deepEqual(JSON.parse(json), { theme: 'ocean', protectOriginals: 'unmarked' });
  await page.locator('#back').press('Enter');
  assert.equal(await page.locator('#protect h2:focus').count(), 1);
  await step(page, 'galleries');
  await page.locator('#publishing').selectOption('auto');
  assert.ok(await page.locator('#discovery').isVisible());
  await step(page, 'export');
  assert.deepEqual(await values(), { ...setup, GALLERIES: 'auto' });
  await importSettings(page, JSON.parse(json));
  await page.getByText(/Imported appearance/).waitFor();
  assert.deepEqual(await values(), { ...setup, GALLERIES: 'auto' });
  await step(page, 'galleries');
  await page.locator('#publishing').selectOption('');
  await step(page, 'export');
  assert.deepEqual(await values(), { SITE_NAME: setup.SITE_NAME, SITE_SLOGAN: setup.SITE_SLOGAN });
  await step(page, 'identity');
  await page.locator('#siteName').fill('   ');
  await step(page, 'export');
  assert.deepEqual(await values(), { SITE_SLOGAN: setup.SITE_SLOGAN });
  await page.locator('#reset').press('Enter');
  assert.deepEqual(await values(), {});
  assert.equal(await page.locator('#protectOriginals').inputValue(), 'unmarked');
  assert.deepEqual(JSON.parse(await download(page, null)), { protectOriginals: 'unmarked' });
  assert.deepEqual(await page.evaluate(() => [localStorage.length, sessionStorage.length]), [0, 0]);
  await load();
  await step(page, 'export');
  assert.deepEqual(await values(), {});
  assert.equal(await page.locator('#protectOriginals').inputValue(), 'false');
  await importSettings(page, JSON.parse(json));
  await page.getByText(/Imported appearance/).waitFor();
  assert.equal(await download(page, null), json);
  return exported;
}

async function checkBundle(page, load) {
  const preview = await load();
  const backup = async (warning = null) => JSON.parse(await download(page, warning, 'downloadBundle'));
  const open = async (value, expected, accept = true) => {
    await page.locator('#notice').evaluate(message => message.replaceChildren());
    const [message] = await Promise.all([
      page.waitForEvent('dialog').then(async dialog => {
        if (accept) await dialog.accept();
        else await dialog.dismiss();
        return dialog.message();
      }),
      importSettings(page, value),
    ]);
    assert.match(message, expected);
    await page.getByText(accept ? /Imported Studio bundle/ : /Import cancelled/).waitFor();
  };
  const blank = {
    format: 'darkroom-studio', version: 1,
    site: { name: '', slogan: '', galleries: '' }, appearance: {},
  };
  assert.deepEqual(await backup(/make originals public/), blank);
  const site = { name: 'A & B', slogan: 'Light · Montréal', galleries: 'featured,urban,film' };
  const appearance = {
    ...protectedFile, typography: 'natural', theme: 'auto', background: 'still', cornerRadius: 0, useGalleryOrder: true,
    galleries: [{ id: 'film', layout: 'urban', cover: 'sea.png', photoOrder: ['sea.png'],
      focalPoints: { 'sea.png': [0, 91] } }],
    photoText: [{ gallery: 'film', file: 'sea.png', caption: '', description: 'I\nII', alt: 'Blue' }],
  };
  await importSettings(page, appearance);
  await page.getByText(/Imported appearance/).waitFor();
  await page.locator('#siteName').fill(' ' + site.name + ' ');
  await page.locator('#siteSlogan').fill(site.slogan);
  await step(page, 'galleries');
  await page.locator('#publishing').selectOption('builtins');
  await step(page, 'export');
  await page.locator('#downloadBundle').press('Enter');
  await page.locator('#notice').filter({ hasText: /Choose at least one/ }).waitFor();
  await step(page, 'galleries');
  for (const id of ['film', 'urban', 'featured']) await page.locator('#folders [value=' + id + ']').check();
  // Opening Urban for text must leave Film as the only ranked gallery.
  const png = await makePhoto(page)('red', 60, 40);
  const urban = { gallery: 'urban', file: 'city.png', caption: 'City lights' };
  await page.locator('#galleryId').fill('https://photos.example/urban');
  await page.locator('#textGallery').press('Enter');
  await page.locator('#pictures').setInputFiles({ ...png, name: urban.file });
  await page.locator('#covers .editText').press('Enter');
  const title = page.getByRole('textbox', { name: 'Title', exact: true });
  await title.fill(urban.caption);
  await page.locator('#applyText').press('Enter');
  appearance.photoText.push(urban);
  await page.locator('#galleryList button').filter({ hasText: 'film' }).press('Space');
  await step(page, 'style');
  await page.locator('#name').fill('Trial only');
  await page.locator('#pictures').setInputFiles(png);
  await preview.locator('.book img[src^="blob:"]').first().waitFor();
  await page.locator('#mark').setInputFiles(png);
  await preview.locator('.brand__logo').waitFor();
  await step(page, 'protect');
  await page.locator('#watermark').setInputFiles(png);
  await page.getByText('Preview my watermark').waitFor();
  const saved = await backup();
  assert.deepEqual(saved, { ...blank, site, appearance });
  await step(page, 'export');
  await open(blank, /make originals public/, false);
  const automatic = { ...blank, site: { ...blank.site, galleries: 'auto' },
    appearance: { ...protectedFile, protectOriginals: 'unmarked' } };
  await open(automatic, /Remove the visible watermark/, false);
  await open({ ...saved, site: blank.site }, /Replace all Studio settings/, false);
  assert.deepEqual(await backup(), saved);
  assert.equal(await page.locator('#name').inputValue(), 'Trial only');

  const invalid = [
    { ...blank, version: 2 }, { ...blank, format: 'other' }, { ...blank, site: undefined },
    { ...blank, appearance: undefined }, { ...blank, environment: {} },
    ...[{ name: 'a\nb' }, { slogan: 'x'.repeat(161) }, { name: null }, { logo: 'preview' },
      { galleries: 'auto,film' }, { galleries: 'film,film' }, { galleries: 'film,featured' },
      { galleries: [] }, { galleries: undefined }].map(change => ({ ...blank, site: { ...site, ...change } })),
    ...[{ protectOriginals: 'false' }, { galleries: [{ id: 'film', cover: '/private/a.jpg' }] },
      { photoText: [{ gallery: 'film', file: 'a.jpg', extra: 'x' }] },
      { photoText: [{ gallery: 'film', file: 'a.jpg', caption: 'x'.repeat(16384) }] },
    ].map(appearance => ({ ...blank, appearance })),
  ];
  for (const text of [
    ...invalid.map(value => JSON.stringify(value)),
    JSON.stringify(saved).replace('"version":1', '"version":1.0'),
    JSON.stringify(saved).replace('"site":', '"sit\\u0065":{},"site":'),
    JSON.stringify(saved).replace('"protectOriginals":true', '"protectOriginals":false,"protectOriginals":true'),
    ' '.repeat(18432) + JSON.stringify(saved),
  ]) {
    await page.locator('#notice').evaluate(message => message.replaceChildren());
    await page.locator('#settings').setInputFiles({
      name: 'darkroom-studio.json', mimeType: 'application/json', buffer: Buffer.from(text),
    });
    await page.getByText(/Could not import/).waitFor();
  }
  assert.deepEqual(await backup(/last import failed/), saved);
  assert.equal(await page.locator('#SITE_NAME').inputValue(), site.name);
  assert.ok(await preview.locator('.brand__logo').isVisible());
  await open(saved, /Replace all Studio settings/);
  assert.equal(await page.locator('#name').inputValue(), '');
  assert.ok(await preview.locator('.brand__logo').isHidden());
  assert.equal(await preview.locator('img[src^="blob:"]').count(), 0);
  assert.ok(await page.locator('#useSample').isHidden());
  await load();
  await step(page, 'export');
  await open(automatic, /Replace all Studio settings/);
  assert.deepEqual(await backup(), automatic);
  assert.equal(await page.locator('#GALLERIES').inputValue(), 'auto');
  await open(saved, /Replace all Studio settings/);
  assert.equal(await page.locator('#SITE_NAME').inputValue(), site.name);
  assert.equal(await page.locator('#SITE_SLOGAN').inputValue(), site.slogan);
  assert.equal(await page.locator('#GALLERIES').inputValue(), site.galleries);
  assert.deepEqual(await backup(), saved);
  await step(page, 'galleries');
  await page.locator('#galleryList button').filter({ hasText: 'urban' }).press('Space');
  await page.locator('#missingText button').press('Enter');
  assert.equal(await title.inputValue(), urban.caption);
  await page.locator('#applyText').press('Enter');
  assert.deepEqual(JSON.parse(await download(page, null)), appearance);
  await load();
  await page.locator('#siteName').fill('Replace me');
  await open(blank, /Replace all Studio settings/);
  assert.deepEqual(await backup(/make originals public/), blank);
  // The appearance limit still applies to the compact object on its own.
  const full = { protectOriginals: false, useGalleryOrder: false,
    photoText: [{ gallery: 'film', file: 'sea.png', caption: '雪' }] };
  full.photoText[0].caption += 'x'.repeat(16384 - Buffer.byteLength(JSON.stringify(full)));
  const complete = { ...blank, site: { ...site, name: '雪'.repeat(120), slogan: '雪'.repeat(160) },
    appearance: full };
  await open(complete, /Replace all Studio settings/);
  assert.deepEqual(await backup(/make originals public/), complete);
  assert.deepEqual(JSON.parse(await download(page)), full);
  assert.deepEqual(await page.evaluate(() => [localStorage.length, sessionStorage.length]), [0, 0]);
}

async function checkProfileUndo(page, load) {
  const preview = await load();
  const field = id => page.locator('#' + id);
  const press = id => field(id).press('Enter');
  const save = async name => {
    await field('profileName').fill(name);
    await press('saveProfile');
  };
  const erase = async id => {
    await field(id).press('Control+a');
    await field(id).press('Backspace');
    assert.equal(await field(id).inputValue(), '');
  };
  const undo = async (id, expected = '') => {
    await field(id).press('Control+z');
    assert.equal(await field(id).inputValue(), expected, id);
  };
  const changeSite = async action => {
    page.once('dialog', dialog => dialog.accept());
    await press(action);
  };
  await page.locator('#profiles summary').click();
  await save('Blue');
  await field('siteSlogan').fill('Red private');
  await save('Red');
  await erase('siteSlogan');
  await field('profileList').selectOption('Blue');
  await changeSite('switchProfile');
  await undo('siteSlogan');
  const blue = JSON.parse(await download(page, /make originals public/, 'downloadBundle'));
  assert.equal(blue.site.slogan, '');

  await step(page, 'galleries');
  await page.locator('#organiser summary').click();
  await field('galleryId').fill('BlueGallery');
  await erase('galleryId');
  await step(page, 'style');
  await field('name').fill('Blue trial');
  await erase('name');
  await step(page, 'identity');
  await erase('profileName');
  await field('siteName').fill('Blue private');
  await erase('siteName');
  await press('openQr');
  await field('qrUrl').fill('https://photos.example/blue');
  await erase('qrUrl');
  await press('closeQr');
  await changeSite('newProfile');
  await undo('siteName');
  await undo('profileName');
  await press('openQr');
  await undo('qrUrl');
  await field('qrUrl').fill('https://photos.example/green');
  await press('makeQr');
  assert.equal(await field('qrDestination').textContent(), 'https://photos.example/green');
  await field('qrUrl').press('End');
  await field('qrUrl').press('Backspace');
  assert.ok(await field('qrResult').isHidden());
  await press('closeQr');
  await step(page, 'style');
  await undo('name');
  await field('name').fill('Green trial');
  assert.equal(await preview.locator('.brand__name').textContent(), 'Green trial');
  await step(page, 'galleries');
  await page.locator('#organiser summary').click();
  await undo('galleryId');
  await field('galleryId').fill('GreenGallery');
  await press('galleryId');
  assert.equal(await field('editing').textContent(), 'Editing GreenGallery');
  await step(page, 'identity');
  await field('siteName').fill('Green');
  await field('siteSlogan').fill('New slogan');
  await erase('siteSlogan');
  await undo('siteSlogan', 'New slogan');
  assert.equal(await preview.locator('.brand__name').textContent(), 'Green');
  assert.equal(await preview.locator('.brand__slogan').textContent(), 'New slogan');
  await save('Green');
  await Promise.all([page.waitForEvent('download'), press('backupProfiles')]);
  await press('confirmBackup');
}

async function checkProfiles(page, load) {
  const preview = await load();
  const press = id => page.locator('#' + id).press('Enter');
  const name = page.locator('#profileName');
  const list = page.locator('#profileList');
  const wouldWarn = () => page.evaluate(() =>
    !window.dispatchEvent(new Event('beforeunload', { cancelable: true })));
  const confirm = async (action, ...answers) => {
    const messages = [];
    const reply = dialog => {
      messages.push(dialog.message());
      return answers[messages.length - 1] ? dialog.accept() : dialog.dismiss();
    };
    page.on('dialog', reply);
    await action();
    page.off('dialog', reply);
    assert.equal(messages.length, answers.length);
    return messages;
  };
  const backup = async () => {
    const [file] = await Promise.all([page.waitForEvent('download'), press('backupProfiles')]);
    assert.equal(file.suggestedFilename(), 'darkroom-profiles.json');
    return JSON.parse(await fs.readFile(await file.path(), 'utf8'));
  };
  const north = {
    format: 'darkroom-studio', version: 1,
    site: { name: 'Winter', slogan: 'In the snow', galleries: 'film' },
    appearance: { ...protectedFile, theme: 'auto', background: 'starfield', useGalleryOrder: true,
      galleries: [{ id: 'film', layout: 'film', cover: 'ice.png', photoOrder: ['ice.png'],
        focalPoints: { 'frost.png': [3, 88] } }],
      photoText: [{ gallery: 'film', file: 'ice.png', caption: 'Glacier', alt: 'Ridge', copyright: 'North credit' },
        { gallery: 'film', file: 'wind.png', description: 'Blizzard' }] },
  };
  const south = { ...north, site: { name: 'Summer', slogan: '', galleries: '' }, appearance: {} };
  const saved = { format: 'darkroom-profiles', version: 1, profiles: [
    { name: 'North', bundle: north }, { name: 'South', bundle: south },
  ] };
  const open = async value => {
    await importSettings(page, value);
    await page.locator('#saveProfile:enabled').waitFor({ state: 'attached' });
  };
  await confirm(() => open(north), true);
  await page.locator('#profiles summary').click();
  await name.fill('   ');
  await press('saveProfile');
  assert.equal(await list.locator('option').count(), 0);
  await name.fill(' North ');
  await press('saveProfile');
  assert.ok(await wouldWarn());
  // Simulate a download that starts but never writes a file.
  await page.evaluate(() => {
    const click = HTMLAnchorElement.prototype.click;
    HTMLAnchorElement.prototype.click = () => {};
    try { document.getElementById('backupProfiles').click(); }
    finally { HTMLAnchorElement.prototype.click = click; }
  });
  assert.ok(await wouldWarn());
  assert.ok(await page.locator('#confirmBackup').isVisible());
  await step(page, 'galleries');
  const photo = { ...await makePhoto(page)('blue', 80, 40), name: 'ice.png' };
  await page.locator('#pictures').setInputFiles(photo);
  await preview.getByText('Glacier').waitFor();
  await page.locator('#covers .editText').press('Enter');
  await page.getByRole('textbox', { name: 'Title', exact: true }).fill('New glacier caption');
  await press('applyText');
  await press('bulkText');
  await page.locator('#selectPhotos').press('Space');
  await page.locator('#sharedFields').getByRole('combobox', { name: 'Copyright' }).selectOption('Replace');
  await page.locator('#sharedFields').getByRole('textbox', { name: 'New Copyright' }).fill('Draft credit');
  await press('reviewBulk');
  await press('applyBulk');
  assert.match(await preview.locator('figcaption').textContent(), /Draft credit/);
  await page.locator('#layout').selectOption('urban');
  await page.locator('#missingPoints button').press('Enter');
  await press('cancelPoint');
  await step(page, 'protect');
  await page.locator('#mark').setInputFiles(photo);
  await preview.locator('.brand__logo').waitFor();
  await page.locator('#watermark').setInputFiles(photo);
  await page.getByText('Preview my watermark').waitFor();
  await step(page, 'style');
  await page.locator('#name').fill('Trial');
  await page.locator('#template').selectOption('Still waters');
  await press('applyTemplate');
  await step(page, 'export');
  await step(page, 'identity');
  await page.locator('#siteName').fill('Unsaved');
  if (await page.locator('#openQr').count()) {
    await press('openQr');
    await page.locator('#qrUrl').fill('https://photos.example/winter');
    await press('makeQr');
    assert.ok(await page.locator('#qrResult').isVisible());
    await press('closeQr');
  }
  assert.match((await confirm(() => press('saveProfile'), false))[0], /Overwrite.*North/s);
  assert.match((await confirm(() => press('newProfile'), true, false))[1], /make originals public/);
  assert.equal(await preview.locator('.brand__name').textContent(), 'Unsaved');
  assert.ok(await preview.locator('.brand__logo').isVisible());
  await confirm(() => press('newProfile'), true, true);
  assert.equal(await name.inputValue(), '');
  assert.equal(await page.locator('#protectOriginals').inputValue(), 'false');
  assert.equal(await page.locator('#folders :checked, #unraid input, #covers li, #galleryList li').count(), 0);
  const stale = /Glacier|New glacier caption|ice\.png|wind\.png|frost\.png|North credit|Draft credit/;
  assert.deepEqual((await page.locator('body').textContent()).split('\n').filter(line => stale.test(line)), []);
  assert.equal(await preview.locator('[src^="blob:"], [style*="blob:"], figcaption').count(), 0);
  assert.ok(await page.locator('#useSample').isHidden());
  assert.ok(await page.locator('#undoTemplate').isDisabled());
  assert.equal(await page.locator('#name').inputValue(), '');
  if (await page.locator('#openQr').count()) {
    await press('openQr');
    assert.equal(await page.locator('#qrUrl').inputValue(), '');
    assert.equal(await page.locator('#qrDestination').textContent(), '');
    assert.equal(await page.locator('#qrPreview').evaluate(canvas => canvas.width), 0);
    await press('closeQr');
  }
  await page.locator('#siteName').fill('Summer');
  await name.fill('South');
  await press('saveProfile');
  assert.ok(await page.locator('#confirmBackup').isHidden());
  assert.deepEqual(await backup(), saved);
  assert.ok(await wouldWarn());
  await press('confirmBackup');
  assert.equal(await wouldWarn(), false);
  await page.locator('#siteName').fill('Summer II');
  assert.ok(await wouldWarn());
  await page.locator('#siteName').fill('Summer');
  await confirm(() => press('saveProfile'), true);
  assert.ok(await wouldWarn());
  assert.ok(await page.locator('#confirmBackup').isHidden());
  await list.selectOption('North');
  assert.equal(await page.locator('#siteName').inputValue(), 'Summer');
  await confirm(() => press('switchProfile'), true);
  assert.deepEqual(JSON.parse(await download(page, null, 'downloadBundle')), north);
  assert.deepEqual(JSON.parse(await download(page, null)), north.appearance);
  await step(page, 'galleries');
  await page.locator('#layout').selectOption('people');
  await step(page, 'identity');
  await list.selectOption('South');
  assert.match((await confirm(() => press('switchProfile'), false))[0], /Discard unsaved/);
  assert.equal(await page.locator('#layout').inputValue(), 'people');
  await confirm(() => press('switchProfile'), true, true);
  assert.deepEqual(JSON.parse(await download(page, /make originals public/, 'downloadBundle')), south);
  assert.deepEqual(await backup(), saved);
  assert.ok(await wouldWarn());
  await press('confirmBackup');
  assert.equal(await wouldWarn(), false);
  assert.deepEqual(await page.evaluate(() => [localStorage.length, sessionStorage.length]), [0, 0]);

  await load();
  assert.equal(await list.locator('option').count(), 0);
  await page.locator('#siteName').fill('Keep draft');
  await open(saved);
  assert.equal(await list.locator('option').count(), 0);
  await press('applyBackup');
  assert.equal(await page.locator('#siteName').inputValue(), 'Keep draft');
  assert.deepEqual(await backup(), saved);
  const changed = { ...saved, profiles: [{ name: 'Third', bundle: south }, { name: 'North', bundle: south }] };
  await open(changed);
  assert.match(await page.locator('#backupEntries').textContent(), /Replace North.*public/s);
  await press('cancelBackup');
  for (const text of [
    JSON.stringify({ ...saved, profiles: [saved.profiles[0], saved.profiles[0]] }),
    JSON.stringify(changed).replace('"North"', '" North "'),
    JSON.stringify(changed).replace('"North"', '"North","extra":true'),
    JSON.stringify(changed).replace('"North"', '"North","n\\u0061me":"Other"'),
    JSON.stringify({ ...changed, profiles: [changed.profiles[0],
      { name: 'North', bundle: { ...south, appearance: { protectOriginals: 0 } } }] }),
    JSON.stringify(saved).replace('"watermarkSize":20', '"watermarkSize":20.0'),
    JSON.stringify(saved).replace('"North credit"', 'null'),
    JSON.stringify(saved).replace('"copyright":', '"copyright":"duplicate","copyright":'),
    ' '.repeat(1024 * 1024) + JSON.stringify(saved),
  ]) {
    await page.locator('#notice').evaluate(node => node.replaceChildren());
    await page.locator('#settings').setInputFiles({
      name: 'bad.json', mimeType: 'application/json', buffer: Buffer.from(text),
    });
    await page.getByText(/Could not import/).waitFor();
  }
  assert.deepEqual(await backup(), saved);
  assert.equal(await page.locator('#siteName').inputValue(), 'Keep draft');
  assert.match(await page.locator('#profileStatus').textContent(), /Unsaved changes/);
  assert.ok(await wouldWarn());
  await checkPendingProfileSwitch(page, photo, changed);
  assert.deepEqual(await backup(), saved);
  assert.deepEqual(JSON.parse(await download(page, null, 'downloadBundle')), north);
  await page.locator('#siteName').fill('Winter II');
  await confirm(() => press('saveProfile'), true);
  saved.profiles[0].bundle.site.name = 'Winter II';
  assert.deepEqual(await backup(), saved);
  await confirm(() => press('reset'), false);
  assert.equal(await page.locator('#siteName').inputValue(), 'Winter II');
  await open(changed);
  await press('applyBackup');
  assert.equal(await page.locator('#siteName').inputValue(), 'Winter II');
  assert.deepEqual((await backup()).profiles, [changed.profiles[1], saved.profiles[1], changed.profiles[0]]);
  await list.selectOption('South');
  await confirm(() => press('switchProfile'), true, true);
  await backup();
  await press('confirmBackup');
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
}

async function checkPendingProfileSwitch(page, photo, changed) {
  // Release real image decodes, a folder scan and a backup read only
  // after the switch. None may publish its result in the new editor.
  await page.evaluate(([bytes, changed]) => {
    const png = new File([Uint8Array.from(bytes)], 'late.png', { type: 'image/png' });
    const backup = new File([JSON.stringify(changed)], 'pending.json');
    const gate = new Promise(resolve => { window.resumeReads = resolve; });
    const decode = Image.prototype.decode;
    Image.prototype.decode = async function () {
      await gate;
      return decode.call(this);
    };
    const read = backup.arrayBuffer.bind(backup);
    backup.arrayBuffer = () => gate.then(read);
    const choose = (id, file) => document.getElementById(id).onchange({ target: { files: [file] } });
    window.reads = Promise.all([
      choose('settings', backup), choose('pictures', png), choose('mark', png), choose('watermark', png),
      scanFolder(async add => { await gate; add('late', png.name, () => png); }),
    ]).finally(() => { Image.prototype.decode = decode; });
  }, [[...photo.buffer], changed]);
  await page.locator('#profileList').selectOption('North');
  page.once('dialog', dialog => dialog.accept());
  await page.locator('#switchProfile').press('Enter');
  const dialogs = [];
  const unexpected = dialog => { dialogs.push(dialog.message()); return dialog.dismiss(); };
  page.on('dialog', unexpected);
  await page.evaluate(() => { window.resumeReads(); return window.reads; });
  page.off('dialog', unexpected);
  assert.deepEqual(dialogs, []);
  assert.equal(await page.locator('#folderStatus').textContent(), '');
  assert.ok(await page.locator('#samples').isHidden());
  assert.equal(await page.frameLocator('iframe').locator('[src^="blob:"]').count(), 0);
  assert.equal(await page.locator('#notice').textContent(), '');
}

async function checkTemplates(browser, page, load) {
  const preview = await load();
  await page.locator('#siteName').fill('Studio North');
  const original = {
    theme: 'classic', logoSize: 56, nameSize: 24, useGalleryOrder: true,
    protectOriginals: 'unmarked', watermarkOpacity: 30,
    galleries: [
      { id: 'featured', cover: 'a.jpg', photoOrder: ['a.jpg'], focalPoints: { 'a.jpg': [1, 99] } },
      { id: 'people', layout: 'film' },
    ],
  };
  await importSettings(page, original);
  await page.getByText(/Imported appearance/).waitFor();
  await step(page, 'style');
  const picker = page.locator('#template');
  const apply = page.locator('#applyTemplate');
  const undo = page.locator('#undoTemplate');
  await picker.selectOption('Still waters');
  assert.equal((await inspect(preview)).layout, 'landscape');
  assert.deepEqual(JSON.parse(await download(page, null)), original);
  assert.equal((await inspect(preview)).layout, 'featured');
  const snapshot = () => preview.evaluate(() => [innerWidth, innerHeight]);
  for (const [name, typography, theme, gallerySpacing, cornerRadius, layout] of [
    ['Still waters', 'gallery', 'ocean', 28, 0, 'landscape'],
    ['Field notes', 'natural', 'forest', 14, 16, 'fauna'],
    ['After hours', 'analog', 'ember', 6, 4, 'urban'],
  ]) {
    await picker.selectOption(name);
    await page.locator('#desktop').click();
    const desktop = [...await snapshot(), await inspect(preview)];
    assert.equal(desktop[2].layout, layout);
    await page.locator('#mobile').click();
    const mobile = [...await snapshot(), await inspect(preview)];
    await apply.press('Enter');
    assert.deepEqual(await inspect(preview), mobile[2]);
    assert.equal(await page.locator('#layout').inputValue(), layout);
    assert.equal(await preview.locator('.brand__name').textContent(), 'Studio North');
    const json = await download(page, null);
    assert.deepEqual(JSON.parse(json), {
      ...original, typography, theme, gallerySpacing, cornerRadius,
      galleries: [{ ...original.galleries[0], layout }, original.galleries[1]],
    });
    await renderer(browser, json, desktop, mobile);
  }
  await undo.press('Enter');
  assert.equal((await inspect(preview)).layout, 'fauna');
  await step(page, 'galleries');
  await page.locator('#layout').selectOption('people');
  await step(page, 'style');
  await picker.selectOption('After hours');
  await apply.press('Enter');
  await page.locator('#gallerySpacing').press('End');
  await undo.press('Enter');
  assert.equal((await inspect(preview)).layout, 'people');
  assert.equal((await inspect(preview)).gap, '32px');
  await importSettings(page, original);
  await page.getByText(/Imported appearance/).waitFor();
  await picker.selectOption('Field notes');
  await apply.press('Enter');
  await undo.press('Enter');
  assert.deepEqual(JSON.parse(await download(page, null)), original);
  await picker.selectOption('After hours');
  await apply.press('Enter');
  await importSettings(page, original);
  await page.getByText(/Imported appearance/).waitFor();
  assert.ok(await undo.isDisabled());
  await picker.selectOption('Still waters');
  await page.locator('#reset').press('Enter');
  assert.ok(await apply.isDisabled());
  assert.deepEqual(JSON.parse(await download(page, null)), { protectOriginals: 'unmarked', watermarkOpacity: 30 });
}

async function check(browser, screenshots) {
  const page = await browser.newPage({ viewport: { width: 1440, height: 960 }, hasTouch: true });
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
  if (process.argv[2] === '--themes-only' || (!process.argv[2].startsWith('--') && !process.argv.includes('--text-only'))) {
    if (!process.argv.includes('--backgrounds-only')) {
      await require('./linkstack.cjs')({ browser, page, load, step, inspect, checkMotion, download, importSettings, renderer });
    }
    if (!process.argv.includes('--themes-only')) await checkBackgrounds(browser, page, load);
  }
  if (process.argv.includes('--backgrounds-only') || process.argv.includes('--themes-only')) {
    assert.deepEqual(errors, []);
    await page.close();
    return;
  }
  await checkPortfolio(page, load);
  if (process.argv.includes('--text-only')) {
    await checkBulkText(page, load);
    await checkPhotoText(page, load);
    await checkProfiles(page, load);
    if (process.argv[2] !== '--text-only') await checkManualPhotoText(browser, page, load);
    assert.deepEqual(errors, []);
    await page.close();
    return;
  }
  if (process.argv[2] === '--portfolio-only') {
    await checkImportedPoints(page, load);
    await checkFolders(page, load);
    await checkFolderEdits(page, load);
    assert.deepEqual(errors, []);
    await page.close();
    return;
  }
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

  await step(page, 'style');
  const picker = page.getByRole('combobox', { name: /Typography/ });
  await picker.focus();
  await page.keyboard.press('Enter');
  const presets = page.locator('#presets').getByRole('option');
  assert.equal(await presets.count(), 8);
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
    const option = presets.nth(i);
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
  if (screenshots) {
    await page.locator('input[value=auto]').press('Space');
    await page.screenshot({ path: 'automatic.png' });
  }

  const input = page.locator('#settings');
  await input.setInputFiles(file('appearance.example.json'));
  await page.getByText(/Imported appearance/).waitFor();
  const exported = await download(page);
  assert.deepEqual(JSON.parse(exported), example);
  // Require a fresh error after each attempt without a burst of downloads.
  for (const text of [
    '{', '[]', 'null', '{"theme":"unknown"}', '{"typography":null}', '{"extra":true}',
    '{"background":null}', '{"background":"inherit"}', '{"background":"url(bad)"}',
    '{"background":"still","background":"rain"}',
    '{"theme":"ocean","th\\u0065me":"ember"}', '{"logoSize":"56"}', '{"nameSize":16.0}',
    '{"cornerRadius":-0}', '{"gallerySpacing":3}', '{"cornerRadius":33}', '{"logoSize":81}',
    '{"nameSize":37}', '{"nameSize":16e0}', ' '.repeat(16384) + '{}',
  ]) {
    await page.locator('#notice').evaluate(message => message.replaceChildren());
    await input.setInputFiles({ name: 'bad.json', mimeType: 'application/json', buffer: Buffer.from(text) });
    await page.getByText(/Could not import/).waitFor();
  }
  assert.equal(await download(page, /last import failed.*make originals public/s), exported);

  await page.locator('#name').fill('Local name');
  await page.locator('#pictures').setInputFiles(logo);
  await preview.locator('.book img[src^="blob:"]').waitFor();
  await page.locator('#mark').setInputFiles(logo);
  await preview.locator('.brand__logo').waitFor();
  assert.equal(await download(page), exported);
  assert.equal(await page.evaluate(() => localStorage.length), 0);
  const snapshot = async () => [await preview.evaluate(() => innerWidth),
    await preview.evaluate(() => innerHeight), await inspect(preview)];
  const desktop = await snapshot();
  await page.locator('#mobile').click();
  const mobile = await snapshot();
  assert.equal(mobile[0], 390);
  assert.equal(mobile[2].logo, '48px');
  assert.equal(desktop[2].logo, '56px');
  await page.setViewportSize({ width: 320, height: 740 });
  const reloaded = await load();
  if (screenshots) await page.screenshot({ path: 'mobile.png' });
  assert.deepEqual(JSON.parse(await download(page)), {});
  assert.equal(await reloaded.locator('.brand__logo').isVisible(), false);
  assert.equal(await reloaded.locator('.book img').count(), 3);
  assert.equal(await reloaded.locator('.brand__name').textContent(), 'Alex Rowan');
  await step(page, 'style');
  await picker.click();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await presets.filter({ hasText: 'Analog' }).click();
  await page.locator('#reset').click();
  assert.deepEqual(JSON.parse(await download(page)), {});
  assert.equal((await inspect(reloaded)).radius, '10px');
  assert.equal(await page.evaluate(() => localStorage.length), 0);

  const setup = await checkStudio(page, load);
  await checkBundle(page, load);
  await checkProfileUndo(page, load);
  await checkProfiles(page, load);
  if (process.argv[2] === '--settings-only') {
    assert.deepEqual(errors, []);
    await page.close();
    return;
  }
  await renderer(browser, exported, desktop, mobile, null, setup);
  await checkWatermark(browser, page, load);
  await checkImportedPoints(page, load);
  await checkFolders(page, load);
  await checkFolderEdits(page, load);
  await checkManualPhotoText(browser, page, load);
  await checkBulkText(page, load);
  await checkPhotoText(page, load);
  await checkOrganiser(browser, page, load);
  await checkTemplates(browser, page, load);
  await page.addInitScript(() => Object.defineProperty(window, 'localStorage', {
    get() { throw new DOMException('denied', 'SecurityError'); },
  }));
  const denied = await load();
  await input.setInputFiles(file('appearance.example.json'));
  await page.getByText(/Imported appearance/).waitFor();
  assert.equal(await download(page), exported);
  await page.locator('#reset').click();
  assert.deepEqual(JSON.parse(await download(page)), {});
  await checkAutomatic(browser, page, denied);
  await step(page, 'protect');
  await importSettings(page, protectedFile);
  await page.getByText(/Imported appearance/).waitFor();
  await page.locator('#watermarkSize').press('Home');
  assert.deepEqual(JSON.parse(await download(page, null)), { ...protectedFile, watermarkSize: 5 });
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
