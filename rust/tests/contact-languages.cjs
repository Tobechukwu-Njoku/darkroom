// node tests/contact-languages.cjs ORIGIN
// Loopback only, MULTILINGUAL=true, at least 19 synthetic photos in film, no mail settings.
const assert = require('node:assert/strict');
const { chromium, firefox, webkit } = require('playwright');
const origin = new URL(process.argv[2]);
assert.equal(origin.hostname, '127.0.0.1');

const cases = [
  ['en', 'Enter your name.', 'Enter a valid email address.', 'Enter a message.',
    'This photo is unavailable.', 'Your message is on its way.'],
  ['fr', 'Saisissez votre nom.', 'Saisissez une adresse e-mail valide.', 'Saisissez un message.',
    'Cette photo est indisponible.', 'Votre message est en route.'],
  ['es', 'Escribe tu nombre.', 'Escribe una dirección de correo electrónico válida.', 'Escribe un mensaje.',
    'Esta foto no está disponible.', 'Tu mensaje está en camino.'],
  ['de', 'Gib deinen Namen ein.', 'Gib eine gültige E-Mail-Adresse ein.', 'Gib eine Nachricht ein.',
    'Dieses Foto ist nicht verfügbar.', 'Deine Nachricht ist unterwegs.'],
  ['it', 'Inserisci il tuo nome.', 'Inserisci un indirizzo email valido.', 'Inserisci un messaggio.',
    'Questa foto non è disponibile.', 'Il tuo messaggio è in viaggio.'],
];

async function checkPartialSelection(page) {
  const expected = [
    ['en', 'Some favourites are unavailable.', 'Your message was not sent.'],
    ['fr', 'Certains favoris sont indisponibles.', 'Votre message n’a pas été envoyé.'],
    ['es', 'Algunos favoritos no están disponibles.', 'Tu mensaje no se ha enviado.'],
    ['de', 'Einige Favoriten sind nicht verfügbar.', 'Deine Nachricht wurde nicht gesendet.'],
    ['it', 'Alcuni preferiti non sono disponibili.', 'Il tuo messaggio non è stato inviato.'],
  ];
  for (const [code, warning, unsent] of expected) {
    const suffix = code === 'en' ? '' : '?lang=' + code;
    await page.goto(new URL('/film' + suffix, origin).href);
    const kept = await page.locator('.shot .favourite').evaluateAll(buttons => {
      const keys = buttons.slice(0, 19).map(button => button.dataset.key);
      const saved = [...keys, 'missing.photo-' + '0'.repeat(32)];
      localStorage.setItem('darkroom.favourites.v1', JSON.stringify(saved.map(key => ({ key, label: key }))));
      return keys;
    });
    assert.equal(kept.length, 19);
    await page.locator('#show-favourites').press('Enter');
    const dialog = page.locator('#favourites');
    await dialog.locator('summary').press('Enter');
    assert.equal(await dialog.locator('[name=favourite]').count(), 20);
    await dialog.locator('[name=name]').fill('Sam');
    await dialog.locator('[name=email]').fill('sam@example.org');
    await dialog.locator('textarea').fill('Print?');
    await dialog.locator('button[type=submit]').press('Enter');
    await page.waitForURL(new URL('/contact' + suffix, origin).href);

    const form = page.locator('main form');
    const alert = form.locator('[role=alert]:focus');
    await alert.waitFor();
    assert.equal(await form.getByRole('alert').count(), 1);
    assert.equal(await form.getByRole('alert', { name: warning }).count(), 1);
    const lines = alert.locator('li');
    assert((await lines.first().textContent()).startsWith(warning));
    assert.equal(await lines.last().textContent(), unsent);
    const box = await alert.boundingBox();
    assert(box.y >= 0 && box.y + box.height <= 568, JSON.stringify(box));
    assert.deepEqual(await form.locator('[name=favourite]').evaluateAll(nodes => nodes.map(n => n.value)), kept);
    assert.equal(await form.locator('textarea').inputValue(), 'Print?');
    await page.keyboard.press('Tab');
    assert.equal(await page.locator(':focus').getAttribute('name'), 'name');
  }
}

async function check(browser, javaScriptEnabled) {
  const page = await browser.newPage({
    javaScriptEnabled, viewport: { width: 320, height: 568 },
  });
  page.setDefaultTimeout(7000);
  const form = page.locator('main form');
  const submit = form.locator('button[type=submit]');
  const inside = async () => {
    const overflow = await page.locator('main :is(h1, p, li, label, input:not([hidden]), textarea, button, a)')
      .evaluateAll(nodes => nodes.filter(node => {
        const rect = node.getBoundingClientRect();
        // Inline links have a rendered rectangle but no client width in Firefox.
        return rect.left < 0 || rect.right > innerWidth ||
          (node.clientWidth > 0 && node.scrollWidth > node.clientWidth + 1);
      }).map(node => node.outerHTML.slice(0, 120)));
    assert.deepEqual(overflow, []);
  };
  await page.goto(new URL('/film', origin).href);
  const enquiry = await page.locator('.enquire').first().getAttribute('href');
  const photo = new URL(enquiry, origin).searchParams.get('photo');
  assert(photo);
  for (const [code, name, email, message, missing, confirmation] of cases) {
    const suffix = code === 'en' ? '' : '?lang=' + code;
    const path = '/contact' + suffix;
    await page.goto(new URL('/contact?photo=missing&lang=' + code, origin).href);
    assert((await form.locator('[role=alert]').textContent()).startsWith(missing));
    await inside();
    await page.goto(new URL(enquiry + '&lang=' + code, origin).href);
    assert.equal(await form.getAttribute('action'), path);
    await form.locator('[name=email]').fill('invalid');
    await submit.focus();
    await page.keyboard.press('Enter');
    await page.waitForURL(new URL(path, origin).href);
    assert.equal(await page.locator('html').getAttribute('lang'), code);
    assert.equal(await form.locator('[name=photo]').inputValue(), photo);
    assert.equal(await form.locator('[name=email]').inputValue(), 'invalid');
    await form.locator('ul[role=alert]:focus').waitFor();
    assert.deepEqual(await form.locator('li').allTextContents(), [name, email, message]);
    await inside();

    // Exercise the same success redirect without delivering a message.
    await form.locator('[name=company]').evaluate(input => { input.value = 'test'; });
    for (const [field, value] of [['name', 'Sam'], ['email', 'sam@example.org'], ['message', 'Print?']]) {
      await page.keyboard.press('Tab');
      assert.equal(await page.locator(':focus').getAttribute('name'), field);
      assert.equal(await page.locator(':focus').getAttribute('aria-describedby'), field + '-error');
      await page.locator(':focus').fill(value);
    }
    await page.keyboard.press('Tab');
    assert(await submit.evaluate(button => button === document.activeElement));
    await page.keyboard.press('Enter');
    await page.waitForURL(new URL('/thanks' + suffix, origin).href);
    assert.equal(await page.locator('html').getAttribute('lang'), code);
    assert((await page.locator('main p').textContent()).startsWith(confirmation));
    assert.equal(await page.locator('main a').getAttribute('href'), '/' + suffix);
    await inside();
  }
  if (javaScriptEnabled) await checkPartialSelection(page);
  await page.close();
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) {
    const browser = await engine.launch();
    try {
      for (const scripts of [false, true]) await check(browser, scripts);
    } catch (error) {
      throw new Error(engine.name(), { cause: error });
    } finally {
      await browser.close();
    }
  }
})();
