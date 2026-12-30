// Called by languages.cjs on the two-photo film gallery.
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');

const cases = [
  ['en', 'Photo viewer', 'Previous photograph', 'Share', 'Enquire',
    'Play slideshow', 'Link copied', 'Resume photo 2'],
  ['fr', 'Visionneuse photo', 'Photo précédente', 'Partager', 'Contact',
    'Lancer le diaporama', 'Lien copié', 'Revenir à la photo 2'],
  ['es', 'Visor de fotos', 'Foto anterior', 'Compartir', 'Consulta',
    'Iniciar presentación', 'Enlace copiado', 'Volver a la foto 2'],
  ['de', 'Fotoansicht', 'Vorheriges Foto', 'Teilen', 'Anfrage',
    'Diashow starten', 'Link kopiert', 'Weiter bei Foto 2'],
  ['it', 'Visualizzatore di foto', 'Foto precedente', 'Condividi', 'Contatto',
    'Avvia presentazione', 'Link copiato', 'Riprendi dalla foto 2'],
];

// The default page loads Inter. Exercise the other five preset body faces
// from the same bundled files without requiring five more gallery servers.
const fonts = ['source-sans-3', 'manrope', 'dm-sans', 'nunito-sans', 'ibm-plex-mono'].map(name =>
  [name, readFileSync(join(__dirname, '../assets/fonts', name + '.woff2'), 'base64')]);

async function checkActions(page, code, scripts, downloads = false) {
  await page.evaluate(files => {
    for (const [name, bytes] of files) {
      const data = Uint8Array.from(atob(bytes), c => c.charCodeAt(0));
      document.fonts.add(new FontFace(name, data, { weight: name === 'ibm-plex-mono' ? '400' : '300' }));
    }
  }, fonts);
  await page.waitForFunction(() => [...document.fonts].every(face => face.status === 'loaded'));
  const shot = page.locator('.shot:target');
  const close = shot.locator('.close');
  const tile = downloads ? '#tile-2' : '#tile-1';
  for (const width of downloads ? [393, 320] : [440, 441, 390, 391, 350, 351, 393, 320]) {
    await page.setViewportSize({ width, height: 568 });
    await page.waitForFunction(expected => innerWidth === expected, width);
    await page.locator(tile).press('Enter');
    await close.waitFor();
    const checks = await shot.evaluate((group, names) => {
      const row = group.querySelector('.photo-actions');
      const controls = group.querySelectorAll('.close, .permalink, .enquire, .download, .favourite:not([hidden]), .photo-language summary');
      return names.map(name => {
        row.style.fontFamily = name;
        row.style.fontWeight = name === 'ibm-plex-mono' ? '400' : '300';
        const boxes = Array.from(controls, control => {
          const { left, right, top, width, height } = control.getBoundingClientRect();
          const hit = document.elementFromPoint(left + width / 2, top + height / 2);
          return { left, right, top, width, height, hit: control.contains(hit) };
        });
        return { name, boxes };
      });
    }, ['Inter', ...fonts.map(([name]) => name)]);
    for (const { name, boxes } of checks) {
      const detail = JSON.stringify({ code, scripts, width, name, boxes });
      assert.equal(boxes.length, (scripts ? 5 : 4) + Number(downloads), detail);
      const [exit, ...actions] = boxes;
      assert.equal(exit.right, width - 12, detail);
      let edge = 0;
      for (const box of [...actions, exit]) {
        assert(box.hit && box.width >= 44 && box.height >= 44, detail);
        assert(box.top === exit.top && box.left >= edge && box.right <= width, detail);
        edge = box.right;
      }
    }
    // Leave Analog applied for the actual click. A locator click could wait
    // for an overlay to move or choose a different point inside the link.
    const box = await close.boundingBox();
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    await page.locator(tile + ':target').waitFor();
  }
}

async function checkLoadingMenu(page, origin) {
  await page.setViewportSize({ width: 640, height: 348 });
  // Keep the photograph pending until this page closes.
  await page.route('**/images/**', () => {});
  await page.goto(new URL('/film?lang=fr', origin).href, { waitUntil: 'domcontentloaded' });
  await page.locator('#tile-1').press('Enter');
  const shot = page.locator('.shot:target');
  await shot.locator('.photo-loading:lang(fr)').waitFor();
  await shot.locator('.photo-language summary').press('Enter');
  const german = shot.locator('.photo-language a[hreflang=de]');
  await german.waitFor();
  assert(await german.evaluate(link => {
    const status = link.closest('.shot').querySelector('.photo-loading');
    const a = link.getBoundingClientRect();
    const b = status.getBoundingClientRect();
    const left = Math.max(a.left, b.left), right = Math.min(a.right, b.right);
    const top = Math.max(a.top, b.top), bottom = Math.min(a.bottom, b.bottom);
    if (left >= right || top >= bottom) return false;
    // Include the normally click-through message in the browser's paint order.
    status.style.pointerEvents = 'auto';
    const stack = document.elementsFromPoint((left + right) / 2, (top + bottom) / 2);
    status.style.removeProperty('pointer-events');
    return link.contains(stack[0]) && stack.includes(status);
  }), 'Deutsch must paint above the loading message in the overlap');
  const box = await shot.locator('.close').boundingBox();
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await page.locator('#tile-1:target').waitFor();
}

module.exports = async function viewer(browser, origin, javaScriptEnabled) {
  const page = await browser.newPage({ javaScriptEnabled, viewport: { width: 320, height: 568 } });
  page.setDefaultTimeout(7000);
  // Native fullscreen can resize the emulated phone to the host display.
  // Exercise both labels at 320px. slideshow.cjs covers the native transition.
  if (javaScriptEnabled) await page.addInitScript(() => {
    let full = null;
    const change = element => {
      full = element;
      document.dispatchEvent(new Event('fullscreenchange'));
    };
    Object.defineProperty(document, 'fullscreenEnabled', { value: true });
    Object.defineProperty(document, 'fullscreenElement', { get: () => full });
    Element.prototype.requestFullscreen = async function () { change(this); };
    document.exitFullscreen = async () => change(null);
  });
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  const shot = page.locator('.shot:target');
  const control = selector => shot.locator(selector);
  const press = key => page.keyboard.press(key);
  const enter = selector => control(selector).press('Enter');
  const checkLanguage = async (selector, code) => {
    const matches = await control(selector).evaluateAll((nodes, lang) =>
      nodes.length && nodes.every(node => node.matches(':lang(' + lang + ')')), code);
    assert(matches, selector + ' in ' + code);
  };
  const labelled = async (selector, name) => {
    assert(name);
    assert.equal(await control(selector).getAttribute('aria-label'), name, selector);
    assert.equal(await control(selector).getAttribute('title'), name, selector);
  };
  const fits = async selector => {
    const boxes = await control(selector).evaluateAll(nodes => nodes.filter(c => !c.hidden).map(c => {
      const { left, top, right, bottom } = c.getBoundingClientRect();
      return { left, top, right, bottom };
    }));
    assert(boxes.length);
    for (const [i, box] of boxes.entries()) {
      assert(box.left >= 0 && box.right <= 320 && box.top >= 0 && box.bottom <= 568, JSON.stringify(box));
      for (const other of boxes.slice(i + 1)) {
        assert(box.right <= other.left || other.right <= box.left || box.bottom <= other.top || other.bottom <= box.top,
          JSON.stringify({ selector, box, other }));
      }
    }
  };
  let english, first, second;
  try {
    for (const [code, name, previous, share, enquire, play, copied, resume] of cases) {
      const query = code === 'en' ? '' : '?lang=' + code;
      await page.goto(new URL('/film?source=discard&lang=' + code, origin).href);
      await checkActions(page, code, javaScriptEnabled);
      first ??= await page.locator('#tile-1').getAttribute('href');
      second ??= await page.locator('#tile-2').getAttribute('href');
      await page.locator('#tile-2').press('Enter');
      await control('.close').waitFor();
      assert.equal(new URL(page.url()).hash, second);
      const region = page.getByRole('region', { name, exact: true });
      assert.equal(await region.evaluate(el => el.closest('[lang]').lang), code);
      assert.equal(await control('.prev').getAttribute('aria-label'), previous);
      assert.equal(await control('.permalink').innerText(), share);
      assert.equal(await control('.enquire').innerText(), enquire);
      await fits('.close, .permalink, .enquire, .favourite, .photo-language summary');
      await checkLanguage('.close, .favourite, .saved, .share-status', code);
      const target = '/photo/film.' + second.slice(1) + query + second;
      assert.equal(await control('.permalink').getAttribute('href'), target);
      await enter('.prev');
      await control('#shot-1').waitFor({ state: 'attached' });
      await control('.next').waitFor();
      assert.equal(new URL(page.url()).hash, first);
      await enter('.next');
      await control('#shot-2').waitFor({ state: 'attached' });
      await control('.permalink').waitFor();
      if (!javaScriptEnabled) {
        await enter('.permalink');
        await page.waitForURL(new URL(target, origin).href);
        await enter('.close');
        await page.locator('#tile-2:target').waitFor();
        assert.equal(new URL(page.url()).search, query);
        continue;
      }

      const labels = await region.evaluate(el => ({ ...el.dataset }));
      english ??= labels;
      for (const key of Object.keys(english)) {
        assert(labels[key], key);
        if (code !== 'en' && key !== 'pause') assert.notEqual(labels[key], english[key], key);
      }
      await control('.zoom:enabled').waitFor();
      await fits('.prev, .next, .legend button');
      await labelled('.zoom', labels.zoomIn);
      await press('+');
      await labelled('.zoom', labels.resetZoom);
      await press('0');
      await labelled('.zoom', labels.zoomIn);
      await labelled('.legend .play', play);
      await enter('.legend .play');
      await labelled('.legend .play:focus', labels.pauseShow);
      assert.equal(await control('.play path:first-child').evaluate(p => getComputedStyle(p).display), 'none');
      await press('Space');
      await labelled('.legend .play', play);
      assert.equal(await control('.play path:last-child').evaluate(p => getComputedStyle(p).display), 'none');
      await labelled('.fullscreen', labels.fullscreen);
      await enter('.fullscreen');
      await labelled('.fullscreen', labels.exitFullscreen);
      await enter('.fullscreen');
      await labelled('.fullscreen', labels.fullscreen);
      await labelled('.exhibit', labels.start);
      assert.equal(await control('.exhibit').innerText(), labels.exhibition);
      await enter('.exhibit');
      const playback = control('.exhibition-controls .play:focus');
      assert.equal(await playback.innerText(), labels.pause);
      assert.equal(await control('.end-exhibition').innerText(), labels.exit);
      await press('Space');
      assert.equal(await playback.innerText(), labels.resume);
      await fits('.exhibition-controls button');
      await checkLanguage('.exhibition-controls, .exhibition-controls button', code);
      await press('Escape');
      await control('.exhibit:focus').waitFor();

      await enter('.favourite');
      const saved = await page.locator('#tile-2').getAttribute('aria-label') + ', ' + labels.saved;
      assert.equal(await control('.filmstrip').getAttribute('aria-label'), labels.nearby);
      await checkLanguage('.filmstrip, .show-grid, .filmstrip a', code);
      assert.equal(await control('.filmstrip [aria-current]').getAttribute('aria-label'), saved);
      await labelled('.thumbnails', labels.hide);
      await enter('.thumbnails');
      await labelled('.thumbnails', labels.show);
      await press('Enter');
      await control('.filmstrip [aria-current]:focus').waitFor();
      await press('ArrowLeft');
      assert.equal(await control('.filmstrip a:focus').getAttribute('href'), first);
      await labelled('.show-grid', labels.showAll);
      await enter('.show-grid');
      assert.equal(await control('.overview h2').innerText(), labels.all);
      assert.equal(await control('.back-to-photo').innerText(), labels.back);
      await fits('.overview h2, .back-to-photo');
      await checkLanguage('.overview, .overview h2, .back-to-photo, .photo-grid a', code);
      assert.equal(await control('.photo-grid a:focus').getAttribute('aria-label'), saved);
      await press('Home');
      assert.equal(await control('.photo-grid a:focus').getAttribute('href'), first);
      await press('Escape');
      await control('.show-grid:focus').waitFor();
      await enter('.favourite');

      const url = new URL(target, origin).href;
      await page.evaluate(() => {
        navigator.share = async data => { window.shared = data; };
      });
      await enter('.permalink');
      assert.deepEqual(await page.evaluate(() => window.shared), { url });
      await page.evaluate(() => {
        Object.defineProperty(navigator, 'share', { value: undefined });
        Object.defineProperty(navigator, 'clipboard', { value: { writeText: async url => { window.copied = url; } } });
        window.prompt = (message, url) => { window.prompted = [message, url]; };
      });
      await enter('.permalink');
      await control('.share-status:not(:empty)').waitFor();
      assert.equal(await control('.share-status').innerText(), copied);
      assert.equal(await page.evaluate(() => window.copied), url);
      await page.evaluate(() => { navigator.clipboard.writeText = async () => { throw Error(); }; });
      await enter('.permalink');
      assert.deepEqual(await page.evaluate(() => window.prompted), [labels.copy, url]);
      await page.goto(new URL('/', origin).href);
      await page.goto(new URL('/film' + query, origin).href);
      await page.getByRole('link', { name: resume, exact: true }).press('Enter');
      await control('#shot-2').waitFor({ state: 'attached' });
      assert.equal(new URL(page.url()).search, query);
      assert.equal(new URL(page.url()).hash, second);
    }
    if (javaScriptEnabled) await checkLoadingMenu(page, origin);
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
};

module.exports.checkActions = checkActions;
