// node rust/tests/studio-translations.cjs [rust/target/debug/darkroom]
// Playwright with Chromium, Firefox and WebKit. Only local files are needed.
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { spawnSync } = require('node:child_process');
const { chromium, firefox, webkit } = require('playwright');

const studio = pathToFileURL(path.resolve(__dirname, '../../appearance.html')).href;
const file = 'Mer #1 été.jpg';
// Keep these in step with resolve_browser_paths in photos/model.rs.
const local = [
  './images/film/1%20me.jpg?w=400#view', './%69mages/film/2%20me.jpg?w=400#view',
  '/./images/film/3 me.jpg', 'images/film/./4%20me.jpg',
  'images/other/../film/5%20me.jpg', './%2e/images/film/6%20me.jpg',
];
const ignored = [
  'images/other/hero.jpg?at=12:30', 'images/other/hero.jpg#bad\\path', 'images/other/hero.jpg?\n',
  './images%2Ffilm/x.jpg', './images/film%2Fother/x.jpg', './images/film%5Cother/x.jpg',
  './images/.private/x.jpg', './%69mages/film/%2edraft.jpg', './%2569mages/film/x.jpg',
  '//outside.invalid/images/x.jpg', 'https://outside.invalid/images/x.jpg',
];
const appearance = {
  galleries: [{ id: 'north', photoOrder: ['cloud.png'], cover: 'sea.png', focalPoints: { 'ice.png': [0, 50] } }],
  photoText: [{ gallery: 'film', file, caption: 'English title' }],
};
const original = {
  ...require('./fixtures/translations.json'),
  about: { bio: 'At sea', location: 'London', photo: 'images/about/me.jpg' },
  contact: { endpoint: 'api/contact', email: 'private@example.invalid' },
  socials: [{ type: 'website', url: 'https://example.invalid' }],
  markPlaceholders: true, autoScanFolders: false,
  categories: [{ id: 'film', layout: 'film', title: 'Film', tagline: 'Roaming',
    photos: [{ src: 'images/film/' + encodeURIComponent(file) + '?v=1', w: 3.5, h: 4,
      alt: 'Boat', caption: 'Before Studio', full: false, placeholder: false, feature: true, isolate: false },
      ...local.map((src, i) => ({ src, w: 2, h: 3, caption: 'Local ' + (i + 1) })),
      { src: 'images/film/hero.jpg', w: 2, h: 3, caption: 'Hero' },
      ...ignored.map(src => ({ src, w: 2, h: 3, caption: 'Wrong photo' }))] }],
};

async function serverCheck(bytes) {
  if (!process.argv[2]) return;
  const cwd = await fs.mkdtemp(path.join(os.tmpdir(), 'translations-'));
  try {
    await fs.writeFile(path.join(cwd, 'content.json'), bytes);
    await fs.writeFile(path.join(cwd, 'appearance.json'), JSON.stringify(appearance));
    const check = spawnSync(path.resolve(process.argv[2]), ['check'], {
      cwd, env: { CONFIG_DIR: cwd, MULTILINGUAL: 'true' }, encoding: 'utf8',
    });
    assert.equal(check.status, 0, check.error?.message ?? check.stderr);
  } finally {
    await fs.rm(cwd, { recursive: true, force: true });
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
  const input = key => id('translate-' + key);
  const select = (key, value) => id('translation' + key).selectOption(value);
  const upload = (target, data) => id(target).setInputFiles({
    name: 'content.json', mimeType: 'application/json',
    buffer: Buffer.isBuffer(data) ? data : Buffer.from(JSON.stringify(data)),
  });
  const answer = (accept = true) => page.once('dialog', d => accept ? d.accept() : d.dismiss());
  const download = async (key, name) => {
    const [result] = await Promise.all([page.waitForEvent('download'), press(key)]);
    assert.equal(result.suggestedFilename(), name);
    return fs.readFile(await result.path());
  };
  const exportContent = async warning => {
    let prompt;
    page.once('dialog', dialog => {
      prompt = dialog.message();
      return dialog.accept();
    });
    const bytes = await download('downloadContent', 'content.json');
    if (warning) assert.match(prompt, warning);
    else assert.doesNotMatch(prompt, /earlier draft/);
    return bytes;
  };
  const delayRead = async () => {
    await page.evaluate(() => {
      window.releaseRead = null;
      const read = File.prototype.arrayBuffer;
      File.prototype.arrayBuffer = () => new Promise(resolve => {
        File.prototype.arrayBuffer = read;
        window.releaseRead = () => resolve(new TextEncoder().encode('{"name":"Late"}').buffer);
      });
    });
    await upload('contentFile', {});
    await page.waitForFunction(() => !!window.releaseRead);
  };
  const open = async () => {
    await press('openTranslations');
    await page.locator('#translationTitle:focus').waitFor();
  };
  const narrow = async () => assert(await id('translations').evaluate(d => d.scrollWidth <= d.clientWidth));
  const guarded = () => page.evaluate(() => !dispatchEvent(new Event('beforeunload', { cancelable: true })));

  await upload('settings', appearance);
  await page.getByText(/Imported appearance/).waitFor();
  await id('siteName').fill('Unraid name');
  await open();
  await upload('contentFile', original);
  await page.getByText(/Opened content.json/).waitFor();
  assert.deepEqual(JSON.parse(await exportContent()), original);
  assert.equal(await guarded(), false);
  await narrow();
  assert.deepEqual(await page.locator('#translationFields .textPreview').allTextContents(),
    ['Robin', 'By the sea', 'At sea', 'London']);
  const expected = structuredClone(original);
  const fr = expected.translations.fr;
  for (const [key, value] of Object.entries({ name: 'Port', slogan: 'Bateaux', bio: 'Été 🌊\nHiver', location: 'Paris' })) {
    await input(key).fill(value);
    (key in fr.about ? fr.about : fr)[key] = value;
  }
  await select('Section', 'gallery');
  await select('Gallery', 'film');
  const gallery = fr.galleries.film;
  for (const key of ['title', 'tagline', 'introduction', 'description']) {
    gallery[key] = 'Mer · ' + key;
    await input(key).fill(gallery[key]);
  }
  await select('Section', 'photo');
  const filenames = await id('translationFilename').locator('option').allTextContents();
  assert(!filenames.includes('x.jpg') && !filenames.includes('.draft.jpg'));
  for (let i = 1; i <= local.length; i++) {
    await select('Filename', i + ' me.jpg');
    assert.equal(await id('base-caption').textContent(), 'Local ' + i);
  }
  await select('Filename', 'hero.jpg');
  assert.equal(await id('base-caption').textContent(), 'Hero');
  await select('Filename', '1 me.jpg');
  await input('caption').fill('Portrait');
  gallery.photos['1 me.jpg'] = { caption: 'Portrait' };
  await select('Filename', file);
  await narrow();
  assert.deepEqual(await page.locator('#translationFields .textPreview').allTextContents(),
    ['English title', 'Check site settings', 'Boat']);
  gallery.photos[file] = { caption: 'Aube', description: 'Le port', alt: '<img src=https://example.invalid>' };
  for (const [key, value] of Object.entries(gallery.photos[file])) await input(key).fill(value);
  for (const code of ['es', 'de', 'it']) {
    await select('Language', code);
    assert.equal(await input('alt').getAttribute('lang'), code);
    assert.equal(await input('alt').inputValue(), '');
    await input('alt').fill('Test');
    await page.getByRole('button', { name: 'Use English for Alt text' }).press('Enter');
    assert.equal(await input('alt').inputValue(), '');
    assert.equal(await page.locator('#translate-alt:focus').count(), 1);
    assert.match(await page.locator('label[for=translate-alt]').innerText(), /English fallback/);
  }
  await select('Language', 'fr');
  assert.equal(await input('alt').inputValue(), gallery.photos[file].alt);
  await select('Gallery', 'north');
  for (const name of ['cloud.png', 'sea.png', 'ice.png']) await select('Filename', name);
  await select('Gallery', 'hidden');
  await page.getByText('Enter another gallery').click();
  await page.getByLabel('Exact gallery ID').fill('__proto__');
  await page.getByLabel('Exact gallery ID').press('Enter');
  await page.getByText('Enter another filename').click();
  await page.getByLabel('Exact filename with extension').fill(file);
  await page.getByLabel('Exact filename with extension').press('Enter');
  await input('caption').fill('Other gallery');
  Object.defineProperty(fr.galleries, '__proto__', {
    enumerable: true, value: { photos: { [file]: { caption: 'Other gallery' } } },
  });
  assert.equal(await page.evaluate(() => Object.hasOwn(Object.prototype, 'photos')), false);
  const bytes = await exportContent();
  assert.deepEqual(JSON.parse(bytes), expected);
  await serverCheck(bytes);
  assert.equal(await guarded(), true);
  await press('savedContent');
  assert.equal(await guarded(), false);
  answer();
  await upload('contentFile', bytes);
  await page.getByText(/Opened content.json/).waitFor();
  assert.equal(await input('bio').inputValue(), fr.about.bio);

  // Closing while another file is being read must invalidate its success
  // message as well as its data, even before the queued close event fires.
  for (const rapid of [true, false]) {
    await delayRead();
    assert.match(await id('contentStatus').textContent(), /Opening content.json/);
    if (rapid) {
      await page.evaluate(() => {
        document.getElementById('closeTranslations').click();
        document.getElementById('openTranslations').click();
      });
    } else {
      await page.keyboard.press('Escape');
      await page.getByText(/cancelled.*earlier draft/).waitFor({ state: 'attached' });
      await open();
    }
    await page.evaluate(() => window.releaseRead());
    assert.match(await id('contentStatus').textContent(), /cancelled.*earlier draft/);
    assert.deepEqual(JSON.parse(await exportContent(/cancelled.*earlier draft/)), expected);
  }

  // A malformed, unknown or oversized file must never replace the draft.
  for (const bad of [
    Buffer.from([0xff]), Buffer.alloc(1024 * 1024 + 1), Buffer.from('{"name":"x","\\u006eame":"y"}'),
    null, [], { name: '\ud800\n\udc00' }, { about: { bio: 'Incomplete' } }, { contact: { password: 'unused' } },
    { categories: [] }, { categories: [{ ...original.categories[0], photos: [{ src: 'x', w: 0, h: 1 }] }] },
    { translations: { en: {} } }, { translations: { fr: { about: { bio: false } } } },
    { translations: { fr: { galleries: { contact: {} } } } },
    { translations: { it: { galleries: { film: { photos: { '../x.png': {} } } } } } },
    { translations: { de: { galleries: { film: { photos: { 'a.jpg': { copyright: 'x' } } } } } } },
  ]) {
    await id('contentStatus').evaluate(node => node.replaceChildren());
    await upload('contentFile', bad);
    await page.getByText(/Could not open content.json/).waitFor();
  }
  assert.deepEqual(JSON.parse(await exportContent(/could not be opened.*earlier draft/)), expected);
  await page.keyboard.press('Escape');
  await page.locator('#openTranslations:focus').waitFor();
  await page.locator('#profiles summary').press('Enter');
  await id('profileName').fill('Coast');
  await press('saveProfile');
  const backup = JSON.parse(await download('backupProfiles', 'darkroom-profiles.json'));
  assert.deepEqual(backup.profiles[0].bundle.appearance, appearance);
  assert.doesNotMatch(JSON.stringify(backup), /private@|translations|Other gallery/);
  await press('goExport');
  answer();
  assert.deepEqual(JSON.parse(await download('downloadBundle', 'darkroom-studio.json')), backup.profiles[0].bundle);
  await page.locator('[aria-controls=identity]').press('Enter');
  answer(false);
  await press('newProfile');
  await open();
  assert.deepEqual(JSON.parse(await exportContent(/could not be opened.*earlier draft/)), expected);

  // Even a read completing after a switch and reopening must stay in the old site.
  await delayRead();
  await press('closeTranslations');
  answer();
  await press('newProfile');
  await open();
  await page.evaluate(() => window.releaseRead());
  assert(await id('translationDraft').isHidden());
  await press('newContent');
  assert.equal(await input('name').inputValue(), '');
  await input('name').fill('New site');
  assert.deepEqual(JSON.parse(await exportContent()), { translations: { fr: { name: 'New site' } } });
  await press('closeTranslations');
  answer();
  await press('switchProfile');
  await open();
  assert(await id('translationDraft').isHidden());
  assert.equal(await id('translationFields').textContent(), '');
  await press('newContent');
  await input('bio').fill('Unexported');
  await press('closeTranslations');
  answer();
  await press('reset');
  await open();
  assert(await id('translationDraft').isHidden());
  assert.deepEqual(errors, []);
  await page.close();
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      await check(browser);
    } finally {
      await browser.close();
    }
  }
})();
