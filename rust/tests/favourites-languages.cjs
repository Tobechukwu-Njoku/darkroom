// Called by languages.cjs. Both tabs share the selection, each in its own language.
const assert = require('node:assert/strict');

const cases = [
  ['en', 'Favourites', 'Favourite', 'Remove', 'Saved to favourites', 'Removed from favourites',
    '1 of 20', 'Tap the heart', 'Favourites full', 'browser storage'],
  ['fr', 'Favoris', 'Favori', 'Retirer', 'Photo ajoutée aux favoris', 'Photo retirée des favoris',
    '1 sur 20', 'Touchez le cœur', 'La liste des favoris est pleine', 'stockage du navigateur'],
  ['es', 'Favoritos', 'Favorito', 'Quitar', 'Foto añadida a favoritos', 'Foto quitada de favoritos',
    '1 de 20', 'Toca el corazón', 'La lista de favoritos está llena', 'almacenamiento del navegador'],
  ['de', 'Favoriten', 'Favorit', 'Entfernen', 'Zu den Favoriten hinzugefügt', 'Aus den Favoriten entfernt',
    '1 von 20', 'Tippe auf das Herz', 'Favoritenliste voll', 'Browserspeicher'],
  ['it', 'Preferiti', 'Preferito', 'Rimuovi', 'Foto aggiunta ai preferiti', 'Foto rimossa dai preferiti',
    '1 su 20', 'Tocca il cuore', 'Elenco dei preferiti pieno', 'archiviazione del browser'],
];

module.exports = async function favourites(browser, origin) {
  const context = await browser.newContext({ viewport: { width: 320, height: 568 } });
  context.setDefaultTimeout(7000);
  const page = await context.newPage();
  const other = await context.newPage();
  const errors = [];
  for (const tab of [page, other]) tab.on('pageerror', error => errors.push(error.message));
  const open = page.locator('#show-favourites');
  const panel = page.locator('#favourites');
  const status = panel.getByRole('status');
  const heart = page.locator('.shot:target .favourite');
  const notice = page.locator('.shot:target .saved');
  const storage = 'darkroom.favourites.v1';
  const press = (locator, key = 'Enter') => locator.press(key);
  const closePanel = async () => {
    // Native focus restoration can precede the dialog's queued close event.
    await panel.evaluate(dialog => {
      dialog.addEventListener('close', () => { dialog.dataset.closed = ''; }, { once: true });
    });
    await page.keyboard.press('Escape');
    await page.locator('#favourites[data-closed]').waitFor({ state: 'attached' });
    await panel.evaluate(dialog => delete dialog.dataset.closed);
    await page.locator('#show-favourites:focus').waitFor();
  };
  const viewPhoto = async () => {
    await press(page.locator('#tile-2'));
    await page.locator('.shot:target:focus .close').waitFor();
    // A pending decode can reject when Firefox switches picture sources.
    // Wait for usable pixels on the active image before saving the preview.
    await page.waitForFunction(() => {
      const image = document.querySelector('.shot:target picture img');
      return image?.complete && image.naturalWidth > 0;
    });
  };
  try {
    await other.goto(new URL('/urban?lang=fr', origin).href);
    await other.locator('#show-favourites').click();
    await page.bringToFront();
    for (const [code, title, item, remove, saved, removed, count, empty, full, failure] of cases) {
      const query = code === 'en' ? '' : '?lang=' + code;
      const name = n => title + ' (' + n + ')';
      const button = n => page.getByRole('button', { name: name(n), exact: true });
      await page.goto(new URL('/film?source=discard&lang=' + code, origin).href);
      assert.equal(await open.locator('span').first().textContent(), title);
      await press(button(0));
      assert((await status.innerText()).startsWith(empty));
      await closePanel();

      await viewPhoto();
      const key = await heart.getAttribute('data-key');
      const hash = new URL(page.url()).hash;
      assert.equal(key, 'film.' + hash.slice(1));
      assert.equal(await heart.getAttribute('title'), item);
      for (const message of [saved, removed, saved]) {
        await press(heart, 'Space');
        assert.equal(await open.getAttribute('aria-label'), name(Number(message === saved)));
        assert.equal(await notice.innerText(), message);
      }
      const [entry] = await page.evaluate(k => JSON.parse(localStorage.getItem(k)), storage);
      assert.deepEqual(Object.keys(entry).sort(), ['key', 'label', 'preview']);
      assert.equal(entry.key, key);
      await other.locator('#favourites a[href="/film?lang=fr' + hash + '"]').waitFor();
      assert.equal(await other.locator('#show-favourites').getAttribute('aria-label'), 'Favoris (1)');
      await press(page.locator('.shot:target .close'));
      await press(button(1));
      assert((await status.innerText()).includes(count));
      const link = panel.getByRole('link', { name: item + ' 1, ' + entry.label, exact: true });
      assert.equal(await link.getAttribute('href'), '/film' + query + hash);
      assert.equal(await link.locator('img[src^="data:image/jpeg"]').count(), 1);
      const action = panel.locator('li button');
      assert.equal(await action.innerText(), remove);
      const accessible = await action.getAttribute('aria-label');
      assert(accessible.startsWith(remove) && accessible.endsWith(' 1, ' + entry.label));
      await press(panel.locator('summary'));
      assert.equal(await panel.locator('form').getAttribute('action'), '/contact' + query);
      assert.equal(await panel.locator('[name=favourite]').inputValue(), key);
      assert(await panel.evaluate(el => el.scrollWidth <= el.clientWidth));
      await press(action);
      await panel.locator('.close:focus').waitFor();
      assert.equal(await open.getAttribute('aria-label'), name(0));
      await other.locator('#favourites li').waitFor({ state: 'detached' });
      await closePanel();

      // Full list and failed writes must leave the current photo unsaved.
      await page.evaluate(k => localStorage.setItem(k, JSON.stringify(Array.from({ length: 20 },
        (_, i) => ({ key: 'urban.photo-' + String(i).padStart(32, '0'), label: 'Coast' })))), storage);
      await viewPhoto();
      await press(heart);
      assert((await notice.innerText()).includes(full));
      await page.evaluate(k => {
        localStorage.removeItem(k);
        Storage.prototype.setItem = () => { throw new Error('full'); };
      }, storage);
      await press(heart);
      assert((await notice.innerText()).includes(failure));
      assert.equal(await heart.getAttribute('aria-pressed'), 'false');
    }

    // A legacy record carries no language. Ignore injected URLs and invalid keys.
    const key = await heart.getAttribute('data-key');
    await other.evaluate(([k, key]) => {
      const url = 'https://untrusted.invalid/';
      localStorage.setItem(k, JSON.stringify([
        { key, label: 'Coast', url, preview: url }, { key: url + key, label: 'Invalid' },
      ]));
    }, [storage, key]);
    await heart.and(page.locator('[aria-pressed=true]')).waitFor();
    await press(page.locator('.shot:target .close'));
    await press(page.locator('body > .languages [hreflang=de]'));
    await press(page.getByRole('button', { name: 'Favoriten (1)', exact: true }));
    assert.equal(await panel.locator('li img').count(), 0);
    const href = '/' + key.replace('.', '?lang=de#');
    assert.equal(await panel.locator('li a').getAttribute('href'), href);
    // Stop at a validation error. The form and return link keep the same selection.
    await press(panel.locator('summary'));
    assert.equal(await panel.locator('form p').innerText(),
      'Sende eine Nachricht zu allen oben aufgeführten Fotos.');
    await panel.locator('[name=name]').fill('  ');
    await panel.locator('[name=email]').fill('visitor@example.org');
    await panel.locator('[name=message]').fill('Print?');
    await press(panel.locator('[type=submit]'));
    await page.waitForURL(new URL('/contact?lang=de', origin).href);
    await page.locator('[role=alert]:focus').waitFor();
    assert.equal(await page.locator('#name-error').innerText(), 'Gib deinen Namen ein.');
    assert.equal(await page.locator('textarea').inputValue(), 'Print?');
    assert.equal(await page.locator('input[name=favourite]').inputValue(), key);
    assert.equal(await page.locator('a.enquiry').getAttribute('href'), href);
    await press(page.locator('a.enquiry'));
    await heart.and(page.locator('[aria-pressed=true]')).waitFor();
    await press(page.locator('.shot:target .close'));
    await press(open);
    await press(panel.locator('.clear'));
    assert.equal(await open.getAttribute('aria-label'), 'Favoriten (0)');
    assert.deepEqual(errors, []);
  } catch (cause) {
    const focus = await page.evaluate(() => document.activeElement.className);
    throw new Error('Favourites at ' + page.url() + ', focus ' + focus + ', errors ' + errors, { cause });
  } finally {
    await context.close();
  }
};
