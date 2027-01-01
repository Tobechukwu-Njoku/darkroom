// Synthetic ZIP fixtures only. Pass a server binary before --themes-only to check deployed pages too.
const assert = require('node:assert/strict');
const { crc32, deflateRawSync } = require('node:zlib');

function zip(files) {
  const entries = [], index = [];
  let offset = 0;
  for (const [filename, text, deflate = false, declared] of files) {
    const name = Buffer.from('sample/' + filename);
    const bytes = Buffer.from(text);
    const data = deflate ? deflateRawSync(bytes) : bytes;
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(deflate ? 8 : 0, 8);
    local.writeUInt32LE(crc32(bytes), 14);
    local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(declared ?? bytes.length, 22);
    local.writeUInt16LE(name.length, 26);
    entries.push(local, name, data);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50);
    local.copy(central, 6, 4);
    central.writeUInt32LE(offset, 42);
    index.push(central, name);
    offset += local.length + name.length + data.length;
  }
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50);
  end.writeUInt16LE(files.length, 8);
  end.writeUInt16LE(files.length, 10);
  const directory = Buffer.concat(index);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...entries, directory, end]);
}

const readme = (name, version) => ['readme.md', '*\tTheme Name: ' + name + '\r\n*\tTheme Version: ' + version];
const css = (value, size) => ['skeleton-auto.css', ':root { ' + value + ' }', true, size];
const fake = '<script>window.untrusted=true</script><img src="https://example.invalid/a">';
const galaxy = readme('Galaxy', '2.1');
const stars = '--bgColor: #234; --bgColor2: #101522; --accentColor: #FCE;';
const poly = readme('PolySleek', '1.2');
const storm = [readme('Cloudy Storm', '1.4'), ['skeleton-auto.css', 'body { color: white }'],
  ['extra/custom-assets/fog.png', fake], ['extra/custom-assets/three.min.js', fake],
  ['extra/custom-body-end.blade.php', fake]];

module.exports = async function checkThemes({ browser, page, load, step, inspect, checkMotion, download, importSettings, renderer }) {
  const viewport = page.viewportSize();
  await page.setViewportSize({ width: 320, height: 740 });
  const preview = await load();
  const initial = { cornerRadius: 11, theme: 'forest', background: 'still' };
  await importSettings(page, initial);
  await page.getByText(/Imported appearance/).waitFor();
  await step(page, 'style');
  const press = id => page.locator('#' + id).press('Enter');
  const current = () => page.evaluate(() => settings);
  const choose = async (buffer, valid = true) => {
    const [picker] = await Promise.all([page.waitForEvent('filechooser'), press('chooseTheme')]);
    await picker.setFiles({ name: 'local.zip', mimeType: 'application/zip', buffer });
    await page.locator('#themeStatus').filter({ hasText: valid ? /Preview only/ : /Settings unchanged/ }).waitFor();
    assert.equal(await page.locator('#applyTheme').isEnabled(), valid);
  };
  const before = await inspect(preview);
  const broken = zip([galaxy, css(stars)]);
  broken[30 + 'sample/readme.md'.length] ^= 1;
  for (const bad of [
    broken, Buffer.alloc(15), Buffer.alloc(8 * 1024 * 1024 + 1),
    zip([galaxy, css(stars), ['../file', 'bad']]),
    zip([galaxy, css(stars), ['README.md', 'duplicate']]),
    zip([galaxy, css(stars), ['second/readme.md', 'multiple']]),
    zip([readme('Galaxy', '2.2'), css(stars)]),
    zip([readme('Cloudy', 'Storm 1.4'), ...storm.slice(1)]),
    zip([readme('Galaxy', '2.1\n* Theme Version: 2.1'), css(stars)]),
    zip([galaxy, css(stars + '--bgColor: #fff;')]),
    zip([galaxy, css(stars.replace('#234', 'url(https://example.invalid/)'))]),
    zip([galaxy, css(stars + ' '.repeat(100000))]),
    zip([galaxy, css(stars + ' '.repeat(100000), 200)]),
    zip(storm.slice(0, -1)), zip([poly, css(stars)]),
  ]) {
    await choose(bad, false);
    assert.deepEqual(await current(), initial);
  }
  assert.deepEqual(await inspect(preview), before);
  await choose(zip([galaxy, css(stars.replace('#234', '#FFF').replace('#FCE', '#000'))]));
  assert.match(await page.locator('#themeStatus').textContent(), /contrast/);
  assert.equal((await inspect(preview)).accent, 'rgb(192, 192, 192)');
  await press('cancelTheme');
  assert.deepEqual(await inspect(preview), before);

  for (const [effect, files, colours] of [
    ['galaxy', [galaxy, css('/* --bgColor: #000; */' + stars + '--other: url(https://example.invalid/);')],
      ['#101522', '#223344', '#ffccee', '#ffffff']],
    ['polysleek', [poly, css('--background-color:#08152a; --menu-active-text-color:#abcdef;' +
      '--button-background-color:#182233; --button-text-color:#fed;')],
      ['#08152a', '#182233', '#abcdef', '#ffeedd']],
    ['cloudy-storm', storm, ['#11111f', '#202338', '#c6dcff', '#ffffff']],
  ]) {
    await page.setViewportSize({ width: 320, height: 740 });
    await choose(zip([...files, ['config.php', fake], ['extra/custom-head.blade.php', fake]]));
    assert.ok(await page.evaluate(() => !window.untrusted));
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    assert.deepEqual(await current(), initial);
    const status = await page.locator('#themeStatus').textContent();
    assert.match(status, /Skipped PHP, Blade/);
    if (effect === 'cloudy-storm') assert.match(status, /Three\.js, fog\.png and lightning/);
    const sample = await inspect(preview);
    assert.equal(sample.effect, effect);
    if (effect === 'galaxy') assert.match(sample.wash, /radial-gradient/);
    else assert.match(sample.layers[0][3], /image\/svg/);
    await checkMotion(preview, effect);
    await press('applyTheme');
    assert.equal(await page.locator('#undoTheme:focus').count(), 1);
    await page.setViewportSize(viewport);
    const snapshot = async id => {
      await press(id);
      return [...await preview.evaluate(() => [innerWidth, innerHeight]), await inspect(preview)];
    };
    const desktop = await snapshot('desktop');
    const mobile = await snapshot('mobile');
    const json = await download(page);
    const [background, glass, accent, text] = colours;
    const expected = { ...initial, theme: { background, glass, accent, text }, background: effect };
    assert.deepEqual(JSON.parse(json), expected);
    if (process.argv[2] !== '--themes-only') await renderer(browser, json, desktop, mobile);
    await press('undoTheme');
    assert.deepEqual(await current(), initial);
  }

  const applyZip = async files => {
    await choose(zip(files));
    await press('applyTheme');
  };
  const applyLook = async name => {
    await page.locator('#template').selectOption(name);
    await press('applyTemplate');
  };

  // Only the palette overlaps. Undoing either tool leaves the other one's
  // settings intact, even when the older operation is undone first.
  for (const [themeFirst, look, files] of [
    [false, 'Still waters', [galaxy, css(stars)]],
    [true, 'After hours', storm],
  ]) {
    for (const undoThemeFirst of [false, true]) {
      for (const manual of [false, true]) {
        if (!themeFirst) await applyLook(look);
        await applyZip(files);
        const imported = await current();
        if (themeFirst) await applyLook(look);
        const template = themeFirst
          ? { typography: 'analog', theme: 'ember', gallerySpacing: 6, cornerRadius: 4 }
          : { typography: 'gallery', theme: 'ocean', gallerySpacing: 28, cornerRadius: 0 };
        const theme = { theme: imported.theme, background: imported.background };
        assert.deepEqual(await current(), themeFirst ? { ...theme, ...template } : { ...template, ...theme });
        const edits = manual ? { theme: 'classic', cornerRadius: 32 } : {};
        if (manual) {
          await page.locator('[name=theme][value=classic]').press('Space');
          await page.locator('#cornerRadius').press('End');
        }
        await press(undoThemeFirst ? 'undoTheme' : 'undoTemplate');
        assert.deepEqual(await current(), { ...initial, ...(undoThemeFirst ? template : theme), ...edits });
        await press(undoThemeFirst ? 'undoTemplate' : 'undoTheme');
        assert.deepEqual(JSON.parse(await download(page)), { ...initial, ...edits });
        if (manual) {
          await importSettings(page, initial);
          await page.getByText(/Imported appearance/).waitFor();
        }
      }
    }
  }

  // Each tool can undo just its last application. The earlier application
  // survives both undos, whether the other tool came before or between.
  const waters = () => applyLook('Still waters');
  const hours = () => applyLook('After hours');
  const starsZip = () => applyZip([galaxy, css(stars)]);
  const clouds = () => applyZip(storm);
  const galaxyStyle = {
    ...initial, background: 'galaxy',
    theme: { background: '#101522', glass: '#223344', accent: '#ffccee', text: '#ffffff' },
  };
  const watersStyle = { ...initial, typography: 'gallery', theme: 'ocean', gallerySpacing: 28, cornerRadius: 0 };
  for (const [sequence, retained] of [
    [[waters, starsZip, clouds], galaxyStyle],
    [[starsZip, waters, hours], watersStyle],
    [[starsZip, waters, clouds], galaxyStyle],
    [[waters, starsZip, hours], watersStyle],
  ]) {
    for (const undoThemeFirst of [false, true]) {
      for (const apply of sequence) await apply();
      await press(undoThemeFirst ? 'undoTheme' : 'undoTemplate');
      await press(undoThemeFirst ? 'undoTemplate' : 'undoTheme');
      assert.deepEqual(JSON.parse(await download(page)), retained);
      await importSettings(page, initial);
      await page.getByText(/Imported appearance/).waitFor();
    }
  }

  // A manual background and a retained template leave no theme change to undo.
  await starsZip();
  await waters();
  await page.locator('#background').selectOption('rain');
  await hours();
  assert.ok(await page.locator('#undoTheme').isDisabled());
  await press('undoTemplate');
  assert.deepEqual(await current(), { ...watersStyle, background: 'rain' });
  await importSettings(page, initial);
  await page.getByText(/Imported appearance/).waitFor();

  await clouds();
  await page.locator('#background').selectOption('rain');
  await press('undoTheme');
  assert.deepEqual(await current(), { ...initial, background: 'rain' });
  await choose(zip(storm));
  await press('applyTheme');
  const bundle = JSON.parse(await download(page, /make originals public/, 'downloadBundle'));
  await press('undoTheme');
  page.once('dialog', dialog => dialog.accept());
  await importSettings(page, bundle);
  await page.getByText(/Imported Studio bundle/).waitFor();
  assert.deepEqual(await current(), bundle.appearance);
  assert.ok(await page.locator('#undoTheme').isDisabled());
  await step(page, 'identity');
  await page.locator('#profiles summary').press('Enter');
  await page.locator('#profileName').fill('Weather');
  await press('saveProfile');
  page.once('dialog', dialog => dialog.accept());
  await press('newProfile');
  page.once('dialog', dialog => dialog.accept());
  await press('switchProfile');
  assert.deepEqual(await current(), bundle.appearance);
  for (const theme of [{ ...bundle.appearance.theme, glass: 'url(bad)' }, { ...bundle.appearance.theme, extra: 1 }]) {
    await importSettings(page, { theme });
    await page.getByText(/Could not import/).waitFor();
    assert.deepEqual(await current(), bundle.appearance);
  }
};
