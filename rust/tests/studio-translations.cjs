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
      alt: 'Boat', caption: 'Before Studio', full: false, placeholder: false, feature: true, isolate: false }] }],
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
  const exportContent = async () => {
    answer();
    return download('downloadContent', 'content.json');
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
  for (const [key, value] of Object.entries({ name: 'Port', slogan: 'Bateaux', bio: 'I\nII', location: 'Paris' })) {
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
  assert.deepEqual(JSON.parse(await exportContent()), expected);

  // A malformed, unknown or oversized file must never replace the draft.
  for (const bad of [
    Buffer.from([0xff]), Buffer.alloc(1024 * 1024 + 1), Buffer.from('{"name":"x","\\u006eame":"y"}'),
    null, [], { about: { bio: 'Incomplete' } }, { contact: { password: 'unused' } },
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
  assert.deepEqual(JSON.parse(await exportContent()), expected);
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
  assert.deepEqual(JSON.parse(await exportContent()), expected);

  // Even a read completing after a switch and reopening must stay in the old site.
  await page.evaluate(() => {
    File.prototype.arrayBuffer = () => new Promise(resolve => {
      window.releaseRead = () => resolve(new TextEncoder().encode('{"name":"Late"}').buffer);
    });
  });
  await upload('contentFile', {});
  await page.waitForFunction(() => !!window.releaseRead);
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
