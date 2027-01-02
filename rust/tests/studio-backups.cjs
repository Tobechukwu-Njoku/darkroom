// node rust/tests/studio-backups.cjs (Playwright, local files only)
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { chromium, firefox, webkit } = require('playwright');

const studio = pathToFileURL(path.resolve(__dirname, '../../appearance.html')).href;
const sites = ['Snow', 'Forest', 'Coast'].map((name, index) => ({
  name,
  bundle: {
    format: 'darkroom-studio', version: 1,
    site: { name: name + ' Studio', slogan: 'By ' + name, galleries: 'film' },
    appearance: {
      ...(index === 0 ? {} : { theme: index === 1 ? 'forest' : 'ocean' }),
      protectOriginals: 'unmarked',
      galleries: [{ id: 'film', cover: 'same.jpg', focalPoints: { 'same.jpg': [index, 90] } }],
      photoText: [{ gallery: 'film', file: 'same.jpg', caption: name }],
    },
  },
  content: {
    contact: { email: name + '@example.invalid' },
    categories: [{ id: 'film', title: name, layout: 'film',
      photos: [{ src: 'images/film/same.jpg', w: 3.5, h: 2 }] }],
    translations: { fr: { name: 'Photo ' + name, galleries: {
      film: { photos: { 'same.jpg': { alt: name + ' "x":<img src=https://example.invalid>' } } },
    } } },
  },
  downloads: [{ gallery: 'film', default: 'web',
    photos: [{ file: 'same.jpg', mode: ['off', 'web', 'original'][index] }] }],
}));
const backup = { format: 'darkroom-profiles', version: 2, profiles: sites };
const legacy = { ...backup, version: 1, profiles: sites.map(({ name, bundle }) => ({ name, bundle })) };
const oldSites = structuredClone(sites);
for (const { bundle } of oldSites) bundle.appearance.background = 'starfield';
oldSites[0].bundle.appearance.theme = {
  background: '#090A0F', glass: '#223344', accent: '#03DAC6', text: '#FFFFFF',
};
const oldBackup = { ...backup, profiles: oldSites };
const oldLegacy = { ...legacy, profiles: oldSites.map(({ name, bundle }) => ({ name, bundle })) };

async function check(browser) {
  const errors = [];
  const prompts = [];
  let accept = true;
  let page;
  async function freshTab() {
    await page?.close();
    page = await browser.newPage({ viewport: { width: 320, height: 700 } });
    page.setDefaultTimeout(8000);
    page.on('pageerror', error => errors.push(error.message));
    page.on('request', request => {
      if (!/^(file|blob|about|data):/.test(request.url())) errors.push(request.url());
    });
    await page.route(/^https?:/, route => route.abort());
    page.on('dialog', dialog => {
      prompts.push(dialog.message());
      return accept ? dialog.accept() : dialog.dismiss();
    });
    await page.goto(studio);
  }
  const id = key => page.locator('#' + key);
  const press = key => id(key).press('Enter');
  const upload = (key, value) => id(key).setInputFiles({
    name: 'configuration.json', mimeType: 'application/json',
    buffer: Buffer.isBuffer(value) ? value : Buffer.from(JSON.stringify(value)),
  });
  const download = async (key, name) => {
    const [file] = await Promise.all([page.waitForEvent('download'), press(key)]);
    assert.equal(file.suggestedFilename(), name);
    return JSON.parse(await fs.readFile(await file.path(), 'utf8'));
  };
  const review = async data => {
    await upload('settings', data);
    await id('backupReview').waitFor();
    assert(await id('backupTitle').evaluate(node => node.matches(':focus')));
    assert(await id('backupReview').evaluate(node => node.scrollWidth <= node.clientWidth));
    assert.equal(await id('applyBackup').textContent(), 'Restore profiles');
  };
  const complete = async () => {
    await press('completeBackup');
    await id('backupReview').waitFor();
    return download('applyBackup', 'darkroom-backup.json');
  };
  const switchTo = async name => {
    await id('profileList').selectOption(name);
    await press('switchProfile');
  };
  const step = name => page.locator('[aria-controls="' + name + '"]').press('Enter');
  const wouldWarn = () => page.evaluate(() =>
    !window.dispatchEvent(new Event('beforeunload', { cancelable: true })));
  await freshTab();
  await upload('settings', oldSites[0].bundle.appearance);
  await id('notice').filter({ hasText: /Imported appearance/ }).waitFor();
  await step('export');
  assert.deepEqual(await download('download', 'appearance.json'), sites[0].bundle.appearance);
  assert.equal(await id('background').count(), 0);

  await freshTab();
  await review(oldLegacy);
  await press('applyBackup');
  assert.deepEqual(await download('backupProfiles', 'darkroom-profiles.json'), legacy);

  await freshTab();
  await page.locator('#profiles summary').press('Enter');
  for (const site of oldSites) {
    await upload('settings', site.bundle);
    await id('notice').filter({ hasText: /Imported Studio bundle/ }).waitFor();
    await press('openTranslations');
    await upload('contentFile', site.content);
    await id('contentStatus').filter({ hasText: /Opened content/ }).waitFor();
    await press('closeTranslations');
    await press('openDownloads');
    await upload('downloadsFile', site.downloads);
    await id('downloadsStatus').filter({ hasText: /Opened downloads/ }).waitFor();
    await press('closeDownloads');
    await id('profileName').fill(site.name);
    await press('savePrivateProfile');
    assert.match(prompts.at(-1), /content\.json \+ downloads\.json/);
  }
  await id('profileName').fill('Snow');
  await press('savePrivateProfile');
  assert.match(await id('profileStatus').textContent(), /Switch to/);
  await id('profileName').fill('Coast');
  accept = false;
  await press('saveProfile');
  assert.match(prompts.at(-1), /Omitted files will be removed/);
  accept = true;
  await press('openTranslations');
  await id('translate-name').fill('Only in this tab');
  await press('closeTranslations');
  await press('openDownloads');
  await id('downloadsDefault').selectOption('off');
  await press('closeDownloads');
  assert.deepEqual(await download('backupProfiles', 'darkroom-profiles.json'), legacy);
  assert(await id('confirmBackup').isHidden());
  await press('completeBackup');
  assert.match(await id('backupScope').textContent(), /Unsaved changes/);
  assert.match(await id('backupEntries').textContent(), /Original downloads/);
  await page.keyboard.press('Escape');
  const saved = await complete();
  assert.deepEqual(saved, backup);
  await press('confirmBackup');
  assert(await wouldWarn()); // The two unsaved edits were excluded.

  await freshTab();
  await review(oldBackup);
  assert.equal(await page.locator('#profileList option').count(), 0);
  await page.keyboard.press('Tab');
  assert.equal(await page.evaluate(() => document.activeElement.id), 'cancelBackup');
  await page.keyboard.press('Tab');
  await page.keyboard.press('Enter');
  assert.equal(await id('siteName').inputValue(), '');
  assert.deepEqual(await complete(), backup);
  for (const site of sites) {
    // Verify isolation on repeated switches, then export from a fresh tab
    // for each installation to avoid browser burst download limits.
    await switchTo(site.name);
    assert.equal(await id('siteName').inputValue(), site.bundle.site.name);
    assert.deepEqual(await page.evaluate(() => [contentEditor.draft, downloadsEditor.draft]),
      [site.content, site.downloads]);
  }
  for (const site of sites) {
    await freshTab();
    await review(oldBackup);
    await press('applyBackup');
    await switchTo(site.name);
    await step('export');
    assert.equal(await id('SITE_NAME').inputValue(), site.bundle.site.name);
    assert.equal(await id('SITE_SLOGAN').inputValue(), site.bundle.site.slogan);
    assert.equal(await id('GALLERIES').inputValue(), site.bundle.site.galleries);
    assert.deepEqual(await download('download', 'appearance.json'), site.bundle.appearance);
    assert.deepEqual(await download('downloadBundle', 'darkroom-studio.json'), site.bundle);
    await press('openTranslations');
    assert.deepEqual(await download('downloadContent', 'content.json'), site.content);
    await press('closeTranslations');
    await press('openDownloads');
    assert(await id('downloadRules').isVisible(), site.name);
    assert.deepEqual(await download('downloadRules', 'downloads.json'), site.downloads);
    await press('closeDownloads');
    await step('identity');
  }

  // A valid addition followed by a bad replacement must change nothing.
  const invalid = overrides => ({ ...backup, profiles: [
    { ...sites[0], name: 'New' }, { ...sites[2], ...overrides },
  ] });
  const raw = JSON.stringify(invalid({}));
  for (const value of [
    { ...backup, version: 3 }, { ...backup, profiles: [sites[0], sites[0]] },
    { ...backup, profiles: Array.from({ length: 51 }, (_, i) => ({ ...sites[0], name: 'Site ' + i })) },
    invalid({ env: {} }), invalid({ content: undefined }), invalid({ downloads: {} }),
    invalid({ content: { contact: { password: 'unsupported' } } }),
    invalid({ content: { translations: { fr: { name: 12 } } } }),
    invalid({ content: { about: { bio: 'Bio', photo: 'data:image/png;base64,AAAA' } } }),
    invalid({ content: { socials: [{ type: 'website', url: 'https://user@example.invalid' }] } }),
    invalid({ content: { name: 'é'.repeat(524288) } }),
    invalid({ downloads: [{ gallery: 'film', default: 'all' }] }),
    invalid({ downloads: [{ gallery: 'x'.repeat(65536) }] }),
    invalid({ bundle: { ...sites[2].bundle, appearance: { unknown: true } } }),
    Buffer.from(raw.replace('"w":3.5', '"w":1,"\\u0077":3.5')),
    Buffer.from(raw.replace('"default":', '"default":"off","default":')),
    Buffer.from(JSON.stringify(oldBackup).replace('"glass":', '"glass":"#000000","glass":')),
    Buffer.from(raw.replace('[0,90]', '[0.0,90]')),
    Buffer.from([0xff]), Buffer.alloc(8 * 1024 * 1024 + 1, 32),
  ]) {
    await id('notice').evaluate(node => node.replaceChildren());
    await upload('settings', value);
    await id('notice').filter({ hasText: /Could not import/ }).waitFor();
    assert(await id('backupReview').isHidden());
  }
  await upload('settings', { ...backup, profiles: Array.from({ length: 48 },
    (_, i) => ({ ...sites[0], name: 'New ' + i })) });
  await id('notice').filter({ hasText: /Up to 50 profiles/ }).waitFor();
  assert.deepEqual(await complete(), backup);
  await review({ ...oldLegacy, profiles: [oldLegacy.profiles[2]] });
  assert.match(await id('backupEntries').textContent(),
    /Replace Coast.*Changes to content.json, downloads.json.*Omitted files will be removed/s);
  await press('cancelBackup');
  assert.deepEqual(await complete(), backup);
  await review({ ...oldLegacy, profiles: [oldLegacy.profiles[2]] });
  await press('applyBackup');
  await press('openTranslations');
  assert.equal(await id('translate-name').inputValue(), 'Photo Coast');
  await press('closeTranslations');
  await switchTo('Coast');
  assert(await id('contentReminder').evaluate(node => node.hidden));
  assert(await id('downloadsReminder').evaluate(node => node.hidden));
  assert.deepEqual((await complete()).profiles, [sites[0], sites[1],
    { ...legacy.profiles[2], content: null, downloads: null }]);

  // A deliberate withdrawal and a new file differ from absent drafts.
  await press('openDownloads');
  await press('newDownloads');
  await press('closeDownloads');
  await press('openTranslations');
  await press('newContent');
  await id('translate-name').fill('Nouveau');
  await press('closeTranslations');
  await press('savePrivateProfile');
  assert(await wouldWarn());
  const updated = await complete();
  assert.deepEqual(updated.profiles[2].downloads, []);
  assert.deepEqual(updated.profiles[2].content, { translations: { fr: { name: 'Nouveau' } } });
  await press('confirmBackup');
  assert.equal(await wouldWarn(), false);
  await review(updated);
  await press('applyBackup');
  await switchTo('Coast');
  await press('openDownloads');
  assert.deepEqual(await download('downloadRules', 'downloads.json'), []);
  await press('closeDownloads');
  assert.deepEqual(await page.evaluate(() => [localStorage.length, sessionStorage.length]), [0, 0]);
  assert.deepEqual(errors, []);
  await page.close();
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      await check(browser);
    } catch (error) {
      console.error(engine.name());
      throw error;
    } finally {
      await browser.close();
    }
  }
})();
