// node rust/tests/studio-downloads.cjs [rust/target/debug/darkroom]
// Only the optional server check needs loopback. Studio stays offline.
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const { once } = require('node:events');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { createInterface } = require('node:readline');
const { pathToFileURL } = require('node:url');
const { chromium, firefox, webkit } = require('playwright');

const studio = pathToFileURL(path.resolve(__dirname, '../../appearance.html')).href;
const name = 'Mer #1 été.jpg';
const appearance = { protectOriginals: 'unmarked', galleries: [{ id: 'film', photoOrder: [name, 'b.jpg'] }] };
const other = { gallery: '__proto__', photos: [{ file: 'Private: "view".HEIC', mode: 'web' }] };
const initial = [{ gallery: 'film', default: 'web', photos: [{ file: name, mode: 'off' }] }, other];

async function serverCheck(bytes, withdrawn) {
  if (!process.argv[2]) return;
  for (const protection of ['false', 'inherit']) {
    const cwd = await fs.mkdtemp(path.join(os.tmpdir(), 'studio-downloads-'));
    try {
      const file = path.join(cwd, 'downloads.json');
      await fs.writeFile(file, bytes);
      await fs.writeFile(path.join(cwd, 'appearance.json'), JSON.stringify(appearance));
      const dir = path.join(cwd, 'photos/film');
      await fs.mkdir(dir, { recursive: true });
      for (const photo of [name, 'b.jpg', 'c.jpg']) {
        await fs.copyFile(path.join(__dirname, 'fixtures/wide.jpeg'), path.join(dir, photo));
      }
      const env = { CONFIG_DIR: cwd, PORT: '0', NO_COLOR: '1', ENCODE_CONCURRENCY: '1',
        DOWNLOADS: 'true', GALLERIES: 'film', PROTECT_ORIGINALS: protection };
      const child = spawn(path.resolve(process.argv[2]), [], { cwd, env, stdio: ['ignore', 'ignore', 'pipe'] });
      const stopped = once(child, 'exit');
      try {
        let port;
        for await (const line of createInterface({ input: child.stderr })) {
          port = line.match(/listening on http:.*:(\d+)/)?.[1];
          if (port) break;
          if (line.includes('ERROR')) throw new Error(line);
        }
        assert(port, 'renderer did not start');
        const base = 'http://127.0.0.1:' + port;
        let links;
        for (let i = 0; i < 100; i++) {
          const page = await (await fetch(base + '/film')).text();
          links = [...page.matchAll(/class="download" href="(\/download\/(\w+)\/[^"]+)"/g)];
          if (links.length >= 2) break;
          await new Promise(resolve => setTimeout(resolve, 100));
        }
        assert.deepEqual(links.map(link => link[2]).sort(),
          protection === 'false' ? ['original', 'web'] : ['web', 'web']);
        for (const [, url, kind] of links) {
          const response = await fetch(base + url);
          assert.equal(response.status, 200);
          assert.equal(response.headers.get('content-type'), kind === 'web' ? 'image/webp' : 'image/jpeg');
        }
        await fs.writeFile(file, withdrawn);
        for (const [, url] of links) assert.equal((await fetch(base + url)).status, 404);
      } finally {
        child.kill();
        await stopped;
      }
    } finally {
      await fs.rm(cwd, { recursive: true, force: true });
    }
  }
}

async function check(browser) {
  const page = await browser.newPage({ viewport: { width: 320, height: 680 } });
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', request => {
    if (!/^(file|blob|data|about):/.test(request.url())) errors.push(request.url());
  });
  await page.route(/^https?:/, route => route.abort());
  await page.goto(studio);
  const id = key => page.locator('#' + key);
  const press = key => id(key).press('Enter');
  const select = (key, value) => id('downloads' + key).selectOption(value);
  const upload = (target, data) => id(target).setInputFiles({
    name: target + '.json', mimeType: 'application/json',
    buffer: Buffer.isBuffer(data) ? data : Buffer.from(JSON.stringify(data)),
  });
  const answer = (accept = true) => page.once('dialog', d => accept ? d.accept() : d.dismiss());
  const download = async (key, name) => {
    const [result] = await Promise.all([page.waitForEvent('download'), press(key)]);
    assert.equal(result.suggestedFilename(), name);
    return fs.readFile(await result.path());
  };
  const exportRules = async warning => {
    let prompt;
    page.once('dialog', dialog => {
      prompt = dialog.message();
      return dialog.accept();
    });
    const bytes = await download('downloadRules', 'downloads.json');
    if (warning) assert.match(prompt, warning);
    else assert.doesNotMatch(prompt, /earlier draft/);
    return bytes;
  };
  const open = async () => {
    await press('openDownloads');
    await page.locator('#downloadsTitle:focus').waitFor();
  };
  const manual = async (kind, value) => {
    await page.locator('#downloads' + kind + 'Picker summary').press('Enter');
    const input = page.locator('#downloads' + kind + 'Picker input');
    await input.fill(value);
    await input.press('Enter');
  };
  const guarded = () => page.evaluate(() => !dispatchEvent(new Event('beforeunload', { cancelable: true })));
  const effective = async pattern => assert.match(await id('downloadsEffective').textContent(), pattern);
  const delayRead = async () => {
    await page.evaluate(() => {
      window.releaseRead = null;
      const read = File.prototype.arrayBuffer;
      File.prototype.arrayBuffer = () => new Promise(resolve => {
        File.prototype.arrayBuffer = read;
        window.releaseRead = () => resolve(new TextEncoder().encode('[{"gallery":"late"}]').buffer);
      });
    });
    await upload('downloadsFile', []);
    await page.waitForFunction(() => !!window.releaseRead);
  };

  await upload('settings', appearance);
  await page.getByText(/Imported appearance/).waitFor();
  await press('openTranslations');
  await upload('contentFile', { categories: [{ id: 'shore', layout: 'film', title: 'Shore',
    photos: [{ src: './images/shore/Cloud%20one.jpg', w: 2, h: 3 }] }] });
  await page.getByText(/Opened content.json/).waitFor();
  await press('closeTranslations');
  await open();
  await press('newDownloads');
  assert.deepEqual(JSON.parse(await exportRules()), []);
  assert.equal(await id('downloadsDefault').inputValue(), 'off');
  assert.equal(await id('downloadsMode').inputValue(), '');
  await select('Gallery', 'shore');
  assert.equal(await id('downloadsFilename').inputValue(), 'Cloud one.jpg');
  answer();
  await upload('downloadsFile', initial);
  await page.getByText(/Opened downloads.json/).waitFor();
  assert.deepEqual(JSON.parse(await exportRules()), initial);
  await effective(/film default → web .*→ off/);
  assert.equal(await id('downloadsMode').inputValue(), 'off');
  await manual('Photo', 'Loop.GiF');
  await effective(/film default → web .*Loop.GiF" → unavailable.*GIF/);
  await select('Mode', 'off');
  await effective(/Loop.GiF" → off$/);
  await select('Mode', 'original');
  await effective(/Loop.GiF" → unavailable.*GIF/);
  await select('Protection', 'false');
  await effective(/Loop.GiF" → original if .*unique/);
  await select('Mode', 'web');
  await effective(/Loop.GiF" → unavailable.*GIF/);
  await select('Mode', 'original');
  await id('downloadsMark').press('Space');
  await effective(/default → watermarked web .*Loop.GiF" → unavailable.*GIF/);
  await select('Protection', 'true');
  await effective(/Loop.GiF" → unavailable.*GIF/);
  await id('downloadsMark').press('Space');
  await select('Protection', 'inherit');
  await select('Default', 'original');
  await select('Filename', 'b.jpg');
  await effective(/film default → web .*→ web/);
  await select('Protection', 'false');
  await effective(/film default → original .*→ original/);
  await id('downloadsMark').press('Space');
  await effective(/film default → watermarked web .*→ watermarked web/);
  assert.match(await id('downloadsPolicy').textContent(), /remain public/);
  await select('Protection', 'true');
  assert.match(await id('downloadsPolicy').textContent(), /Originals protected/);
  await id('downloadsMark').press('Space');
  await effective(/default → off .*→ off/);
  assert.match(await id('downloadsPolicy').textContent(), /cannot start/);
  await select('Protection', 'inherit');
  await select('Mode', 'web');
  await effective(/b.jpg" → web if .*unique.*verified WebP/);
  const expected = structuredClone(initial);
  expected[0].default = 'original';
  expected[0].photos.push({ file: 'Loop.GiF', mode: 'original' }, { file: 'b.jpg', mode: 'web' });
  assert.equal(await guarded(), true);
  const bytes = await exportRules(/GPS/);
  assert.deepEqual(JSON.parse(bytes), expected);
  assert.equal(await guarded(), true);
  await press('savedDownloads');
  assert.equal(await guarded(), false);
  await select('Mode', '');
  await select('Protection', 'false');
  await effective(/b.jpg" → original/);
  await select('Mode', 'web');
  await manual('Gallery', 'another');
  await manual('Photo', 'Private <img src=https:example.invalid>.jxl');
  await select('Mode', 'original');
  assert.equal(await page.locator('#downloads img').count(), 0);
  assert(await id('downloads').evaluate(d => d.scrollWidth <= d.clientWidth));
  assert.deepEqual(JSON.parse(await exportRules())[2], { gallery: 'another',
    photos: [{ file: 'Private <img src=https:example.invalid>.jxl', mode: 'original' }] });
  answer();
  await press('clearDownloadGallery');
  await select('Gallery', 'film');
  answer(false);
  await press('clearDownloadGallery');
  assert.equal(await id('downloadsDefault').inputValue(), 'original');
  assert.equal(await id('downloadsMode').inputValue(), 'off');
  answer();
  await press('clearDownloadGallery');
  const withdrawn = await exportRules();
  assert.deepEqual(JSON.parse(withdrawn), [other]);
  await effective(/default → off .*→ off/);
  answer();
  await upload('downloadsFile', bytes);
  await page.getByText(/Opened downloads.json/).waitFor();

  const rule = { gallery: 'film' };
  const item = { file: 'b.jpg', mode: 'web' };
  for (const bad of [
    Buffer.from([0xff]), Buffer.alloc(65537, 32), Buffer.from('[{"gallery":"film","\\u0067allery":"urban"}]'),
    Buffer.from('[{"gallery":"film","photos":[{"file":"a.jpg","mode":"off","mode":"original"}]}]'),
    null, {}, [['film', 'web']], [rule, rule], [{ gallery: 'contact' }], [{ gallery: 'blank id' }],
    [{ ...rule, default: 'Web' }], [{ ...rule, default: null }], [{ ...rule, default: { original: null } }],
    [{ ...rule, extra: true }], ...[null, {}, [item, item], [['b.jpg', 'off']], [{ file: name }],
      [{ ...item, mode: 'all' }], [{ ...item, extra: false }],
      ...['.x.jpg', 'a.svg', '../x.jpg', 'x\\y.jpg', 'a\nb.jpg', 'a\ud800.jpg'].map(file => [{ ...item, file }]),
    ].map(photos => ({ ...rule, photos })).map(value => [value]),
  ]) {
    await id('downloadsStatus').evaluate(node => node.replaceChildren());
    await upload('downloadsFile', bad);
    await page.getByText(/Could not open downloads.json/).waitFor();
  }
  assert.deepEqual(JSON.parse(await exportRules(/could not be opened.*earlier draft/)), expected);
  await delayRead();
  await page.evaluate(() => {
    document.getElementById('closeDownloads').click();
    document.getElementById('openDownloads').click();
    window.releaseRead();
  });
  assert.deepEqual(JSON.parse(await exportRules(/cancelled.*earlier draft/)), expected);
  await page.keyboard.press('Escape');
  await page.locator('#openDownloads:focus').waitFor();
  await page.locator('#profiles summary').press('Enter');
  await id('profileName').fill('North');
  await press('saveProfile');
  const backup = JSON.parse(await download('backupProfiles', 'darkroom-profiles.json'));
  assert.deepEqual(backup.profiles[0].bundle.appearance, appearance);
  assert.doesNotMatch(JSON.stringify(backup), /Private|downloads|shore/);
  answer(false);
  await press('newProfile');
  await open();
  assert.equal(await id('downloadsFilename').inputValue(), name);
  assert.equal(await id('downloadsDefault').inputValue(), 'original');
  await delayRead();
  await press('closeDownloads');
  // Starting a blank site also requires confirming removal of protection.
  const accept = dialog => dialog.accept();
  page.on('dialog', accept);
  await press('newProfile');
  page.off('dialog', accept);
  await open();
  await page.evaluate(() => window.releaseRead());
  assert(await id('downloadsDraft').isHidden());
  assert.doesNotMatch(await id('downloads').textContent(), /Private|shore|late/);
  assert.equal(await id('downloadsProtection').inputValue(), 'inherit');
  await press('newDownloads');
  await select('Gallery', 'film');
  assert(await id('downloadsMode').isDisabled());
  await select('Default', 'web');
  assert.deepEqual(JSON.parse(await exportRules()), [{ gallery: 'film', default: 'web' }]);
  await press('closeDownloads');
  answer();
  await press('switchProfile');
  await open();
  assert(await id('downloadsDraft').isHidden());

  // The server limit counts UTF-8 bytes. Fall back to compact JSON and
  // refuse an edit that would leave the draft impossible to export.
  const large = [{ gallery: 'film', photos: [{ file: 'x.jpg', mode: 'off' }] }];
  large[0].photos[0].file = 'é'.repeat(Math.floor((65536 - Buffer.byteLength(JSON.stringify(large))) / 2)) + 'x.jpg';
  await upload('downloadsFile', large);
  await page.getByText(/Opened downloads.json/).waitFor();
  await select('Default', 'original');
  assert.match(await id('downloadsStatus').textContent(), /Edit refused/);
  assert.deepEqual(JSON.parse(await exportRules()), large);
  await press('closeDownloads');
  answer();
  await press('reset');
  await open();
  assert(await id('downloadsDraft').isHidden());
  assert.deepEqual(errors, []);
  await page.close();
  return { bytes, withdrawn };
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      const { bytes, withdrawn } = await check(browser);
      if (engine === chromium) await serverCheck(bytes, withdrawn);
    } catch (error) {
      console.error(engine.name());
      throw error;
    } finally {
      await browser.close();
    }
  }
})();
