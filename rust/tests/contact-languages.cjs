// node tests/contact-languages.cjs ORIGIN
// Loopback only, MULTILINGUAL=true, one synthetic film gallery, no mail settings.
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
