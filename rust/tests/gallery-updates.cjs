// cargo test --locked --test pages gallery_update_browsers -- --ignored
// The Rust test supplies a fresh, private folder and runs the real watcher.
const assert = require('node:assert/strict');
const { copyFileSync, renameSync, unlinkSync } = require('node:fs');
const { join } = require('node:path');
const { chromium, firefox, webkit } = require('playwright');
const [, , base, folder] = process.argv;
const path = '/film?lang=fr';
const add = name => copyFileSync(join(__dirname, 'fixtures/wide.jpeg'), join(folder, name + '.jpg'));
const remove = name => unlinkSync(join(folder, name + '.jpg'));

async function waitForPage(route, ready) {
  for (let attempt = 0; attempt < 150; attempt++) {
    const response = await fetch(base + route);
    if (ready(response.status, await response.text())) return;
    await new Promise(resolve => setTimeout(resolve, 200));
  }
  throw new Error('Publication did not reach the expected state on ' + route);
}

function published(names) {
  return waitForPage(path, (status, html) => {
    if (names === null) return status === 404;
    const files = Array.from(html.matchAll(/class="frame"[^>]*>.*?<img [^>]*src="\/images\/film\/(\w+)\.jpg/g), match => match[1]);
    const downloads = html.match(/class="download" href="\/download\/web\//g) || [];
    return status === 200 && files.join() === names.join() && downloads.length === names.length &&
      (files.length || html.includes('src="/assets/tile-'));
  });
}

async function checkOverviewAndLanguage(page, poll) {
  await page.goto(base + path + '#shot-1');
  await page.goto(base + path + '#shot-2');
  const shot = page.locator('.shot:has(#shot-2)');
  await shot.locator('.show-grid').press('Enter');
  await page.locator('.overview[open] .back-to-photo').focus();
  // Wait for the actual queued fragment event before checking focus.
  await page.evaluate(() => {
    addEventListener('hashchange', () => { window.retargeted = true; }, { once: true });
  });
  add('x');
  await poll(['a', 'b', 'c', 'x']);
  await page.waitForFunction(() => window.retargeted);
  await page.locator('.overview[open] .back-to-photo:focus').waitFor();
  await page.goBack();
  await page.locator('.overview[open]').waitFor({ state: 'detached' });
  const menu = page.locator('.shot:has(#shot-1:target) .photo-language');
  await menu.locator('summary').press('Enter');
  await menu.locator('a[hreflang="fr"]').focus();
  add('y');
  await poll(['a', 'b', 'c', 'x', 'y']);
  await page.locator('.shot:target .photo-language[open] a[hreflang="fr"]:focus').waitFor();
  remove('x');
  remove('y');
}

async function checkShareHistory(page, poll) {
  const card = async (description, alt) => {
    for (const [key, prefix] of [['property', 'og'], ['name', 'twitter']]) {
      const value = field => page.locator('meta[' + key + '="' + prefix + ':' + field + '"]').getAttribute('content');
      assert.equal(await value('description'), description);
      assert.equal(await value('image:alt'), alt);
    }
  };
  remove('b');
  remove('c');
  add('IMG_1234');
  add('z');
  await poll(['a', 'IMG_1234', 'z']);
  for (const fragment of [true, false]) {
    // The second share has photographer-supplied French text.
    if (!fragment) {
      add('b');
      await poll(['b', 'z']);
    }
    const share = await page.locator('.shot .permalink').nth(fragment ? 1 : 0).getAttribute('href');
    const url = base + (fragment ? share : share.split('#')[0]);
    await page.goto(url);
    const selected = page.locator(share.slice(share.indexOf('#')));
    if (fragment) await card('Photo 2 sur 3 dans Argentique', 'Photo 2 sur 3 dans Argentique');
    await selected.locator('.next').press('Enter');
    await page.locator('.shot:target picture img[src*="/z.jpg"]').waitFor();
    if (fragment) {
      remove('a');
      await poll(['IMG_1234', 'z']);
      await card('Photo 1 sur 2 dans Argentique', 'Photo 1 sur 2 dans Argentique');
      remove('IMG_1234');
      await poll(['z']);
    } else {
      add('a');
      await poll(['a', 'b', 'z']);
      await card('Le port & la ville', 'Deux voiliers');
      remove('b');
      await poll(['a', 'z']);
    }
    await page.goBack();
    await page.waitForURL(base + path);
    assert.equal((await fetch(url)).status, 404);
    // Exercise both unchanged response paths without a navigation event.
    for (const status of [304, 200]) {
      // WebKit's route.fulfill rejects 304. Supply a bodyless response
      // at the Fetch boundary, retaining the real gallery for the 200.
      await page.evaluate(async ([stale, status]) => {
        history.replaceState(null, '', stale);
        const request = window.fetch;
        window.fetch = async route => status === 304
          ? new Response(null, { status })
          : request(route, { cache: 'no-store' });
        try { await window.poll(); } finally { window.fetch = request; }
      }, [url, status]);
      assert.equal(page.url(), base + path);
    }
    assert.equal((await page.reload()).status(), 200);
  }
  remove('z');
  add('b');
  add('c');
  await poll(['a', 'b', 'c']);
}

async function check(engine) {
  const browser = await engine.launch();
  const errors = [];
  try {
    const context = await browser.newContext({ viewport: { width: 390, height: 640 } });
    const page = await context.newPage();
    page.setDefaultTimeout(6000);
    page.on('pageerror', e => errors.push(e.message));
    const requests = [];
    const photos = [];
    page.on('request', req => requests.push(req));
    page.on('response', response => {
      if (response.ok() && response.url().includes('/images/film/')) photos.push(response.headers()['content-type']);
    });
    // Advance only the polling and slideshow clocks. Publication, network
    // responses, fragment navigation and image loading remain native.
    await page.addInitScript(() => {
      const timeout = window.setTimeout;
      window.setTimeout = (fn, ms, ...args) => {
        if (ms >= 30000 && fn.name === 'check') {
          window.poll = fn;
          return 0;
        }
        return timeout(fn, ms, ...args);
      };
      const interval = window.setInterval;
      window.setInterval = (fn, ms, ...args) => {
        if (ms !== 7000) return interval(fn, ms, ...args);
        window.advance = fn;
        return 0;
      };
    });
    const poll = async names => {
      await published(names);
      await page.evaluate(() => window.poll());
      assert.deepEqual(errors, []);
      assert.equal(await page.locator('.gallery .frame img[src*="/images/"]').count(), names?.length || 0);
      assert.equal(await page.locator('.shot .download').count(), names?.length || 0);
      assert.equal(await page.locator('[href^="/download/original/"]').count(), 0);
    };
    await published([]);
    await page.goto(base + '/?lang=fr&discard=1');
    const placeholders = await page.locator('.frame').count();
    assert(placeholders > 0);
    const fetches = () => requests.filter(request => request.resourceType() === 'fetch').length;
    const before = fetches();
    await page.evaluate(async () => {
      Object.defineProperty(document, 'hidden', { configurable: true, value: true });
      await window.poll();
      delete document.hidden;
    });
    assert.equal(fetches(), before);
    await page.evaluate(() => {
      document.querySelector('#panel-contact').showPopover();
      window.draft = document.querySelector('#panel-contact textarea');
      window.draft.value = 'Bonjour';
      window.draft.focus();
    });
    add('b');
    await poll(['b']);
    assert(await page.evaluate(() => draft === document.activeElement && draft.value === 'Bonjour'));
    await page.keyboard.press('Escape');
    await page.locator('#tile-1').press('Enter');
    const shot = page.locator('.shot:target');
    await shot.locator('.zoom:enabled').waitFor();
    assert.equal(await shot.locator('.play').count(), 0);
    await shot.locator('.favourite').click();
    await page.keyboard.press('+');
    await page.locator('.magnified').waitFor();
    const first = await shot.getAttribute('id');
    const shared = await shot.locator('.permalink').getAttribute('href');
    const download = await shot.locator('.download').getAttribute('href');
    assert.equal(download, '/download/web/film.' + first);
    assert.equal(await shot.locator('.download').getAttribute('aria-label'), 'Télécharger la version web');
    const copy = await fetch(base + download);
    assert.equal(copy.headers.get('content-type'), 'image/webp');
    assert.match(copy.headers.get('content-disposition'), /^attachment/);
    await copy.arrayBuffer();
    // The ordinary fallback keeps its ?original spelling in protected
    // mode. Verify the actual representation of this synthetic JPEG.
    const fallback = await fetch(base + await shot.locator('picture img').getAttribute('src'));
    assert.equal(fallback.headers.get('content-type'), 'image/webp');
    assert.equal(Buffer.from(await fallback.arrayBuffer()).toString('ascii', 8, 12), 'WEBP');
    await page.evaluate(() => { window.picture = document.querySelector('.magnified picture img'); });
    add('a');
    add('c');
    await poll(['a', 'b', 'c']);
    const zoom = await page.evaluate(() => ({
      retained: picture === document.querySelector('.magnified picture img'),
      connected: picture.isConnected, left: document.querySelector('.viewer').scrollLeft,
      id: document.querySelector('.shot:target')?.id, first: picture.closest('.shot')?.id,
    }));
    assert(zoom.retained, JSON.stringify(zoom));
    assert.equal(await shot.getAttribute('id'), first);
    assert.equal(await shot.locator('.close').getAttribute('href'), '#tile-2');
    assert.equal(await shot.locator('.download').getAttribute('href'), download);
    assert.equal(await shot.locator('.legend > span').textContent(), '2 / 3');
    assert.equal(await shot.locator('.play').getAttribute('aria-label'), 'Lancer le diaporama');
    assert.equal(await shot.locator('.saved-thumbnail[aria-current]').count(), 1);
    assert.equal(await shot.locator('.favourite').getAttribute('aria-pressed'), 'true');
    await page.keyboard.press('0');
    await shot.locator('.play').click();
    add('d');
    await poll(['a', 'b', 'c', 'd']);
    assert.equal(await shot.locator('.playing').count(), 1);
    await page.evaluate(() => advance());
    await page.locator('.shot:target:has(#shot-3) .playing').waitFor();
    // A stationary pointer leaves the controls idle during the show.
    await shot.locator('.play').press('Enter');
    // The strip and overview detach and reattach the very same buttons.
    // Press the keyboard without letting a locator refocus either one.
    await shot.locator('.show-grid').focus();
    add('e');
    await poll(['a', 'b', 'c', 'd', 'e']);
    await shot.locator('.show-grid:focus').waitFor();
    await page.keyboard.press('Enter');
    await page.locator('.overview[open] .back-to-photo').focus();
    add('f');
    await poll(['a', 'b', 'c', 'd', 'e', 'f']);
    await page.locator('.overview[open] .back-to-photo:focus').waitFor();
    await page.keyboard.press('Enter');
    await shot.locator('.show-grid:focus').waitFor();
    await page.keyboard.press('Enter');
    await page.keyboard.press('End');
    await page.keyboard.press('ArrowLeft');
    await page.keyboard.press('ArrowLeft');
    remove('a');
    remove('e');
    remove('f');
    await poll(['b', 'c', 'd']);
    assert.equal(await page.locator('.overview[open] a').count(), 3);
    assert.equal(await page.locator('.overview a:focus').getAttribute('data-number'), '3');
    await page.keyboard.press('Escape');
    await shot.locator('.close').press('Enter');
    await page.locator('#tile-2:focus').waitFor();
    await page.locator('#show-favourites').click();
    await page.locator('#favourites summary').click();
    const message = page.locator('#favourites textarea');
    await message.fill('Ma sélection');
    remove('b');
    await poll(['c', 'd']);
    assert.equal(await message.inputValue(), 'Ma sélection');
    assert(await message.evaluate(el => el === document.activeElement));
    assert.equal(await page.locator('#favourites li, input[name=favourite], #' + first).count(), 0);
    assert.equal(await page.locator('[href*="' + first + '"]').count(), 0);
    assert.equal((await fetch(base + download)).status, 404);
    assert(await page.locator('#favourites [type=submit]').isDisabled());
    await page.evaluate(() => {
      window.closedPanel = new Promise(resolve =>
        document.querySelector('#favourites').addEventListener('close', () => resolve(), { once: true }));
    });
    await page.keyboard.press('Escape');
    await page.evaluate(() => closedPanel);
    await page.locator('#show-favourites:focus').waitFor();
    assert.equal((await fetch(base + shared)).status, 404);
    await page.locator('#tile-2').focus();
    const focusedPhoto = await page.locator('.frame:focus').getAttribute('href');
    await context.setOffline(true);
    add('a');
    await published(['a', 'c', 'd']);
    const count = fetches();
    await page.evaluate(() => poll());
    assert.equal(fetches(), count);
    assert.equal(await page.locator('.frame').count(), 2);
    assert.equal(await page.evaluate(() => document.activeElement.id), 'tile-2');
    await context.setOffline(false);
    await page.locator('#tile-3').waitFor();
    assert.equal(await page.evaluate(() => document.activeElement.id), 'tile-3');
    assert.equal(await page.locator('.frame:focus').getAttribute('href'), focusedPhoto);
    const unchanged = page.waitForRequest(r => r.url() === base + path && !!r.headers()['if-none-match']);
    await page.evaluate(() => poll());
    await unchanged;
    // Give a short gallery enough scroll range to check an insertion
    // above the viewport without encoding dozens more files.
    await page.addStyleTag({ content: '.gallery .frame { min-height: 900px } .strip { display: block }' });
    const top = () => page.locator('.frame:focus').evaluate(frame => frame.getBoundingClientRect().top);
    await page.locator('#tile-3').evaluate(frame => frame.scrollIntoView());
    const y = await top();
    add('b');
    await poll(['a', 'b', 'c', 'd']);
    await page.locator('#tile-4:focus').waitFor();
    assert(Math.abs(await top() - y) < 2);
    const link = await page.locator('.shot').last().locator('.permalink').getAttribute('href');
    await page.goto(base + link.split('#')[0]);
    const selected = page.locator(link.slice(link.indexOf('#')));
    await selected.locator('.zoom:enabled').waitFor();
    const activeDownload = await selected.locator('.download').getAttribute('href');
    const canonical = await page.locator('link[rel="canonical"]').getAttribute('href');
    await selected.locator('.close').press('Enter');
    await page.locator('#tile-4:focus').waitFor();
    add('aa');
    await poll(['a', 'aa', 'b', 'c', 'd']);
    await page.locator('.viewer').waitFor({ state: 'hidden' });
    await page.goBack();
    await selected.locator('.filmstrip [aria-current]').waitFor();
    assert.equal(await page.evaluate(() => location.hash), '');
    assert(await selected.evaluate(el => el === document.activeElement && Math.abs(el.getBoundingClientRect().left) < 1));
    // Rename the shared file while the viewer is on another photo. Its
    // canonical and card must still belong to the shared photo.
    await selected.locator('.next').press('Enter');
    await page.locator('.shot:target:has(#shot-1)').waitFor();
    renameSync(join(folder, 'd.jpg'), join(folder, 'bb.jpg'));
    await poll(['a', 'aa', 'b', 'bb', 'c']);
    assert.equal(await page.locator('link[rel="canonical"]').getAttribute('href'), canonical);
    assert.equal(await page.locator('meta[property="og:url"]').getAttribute('content'), canonical);
    const preview = await page.locator('#tile-4').evaluate(frame =>
      frame.closest('figure').querySelector('link[itemprop="contentUrl"]').href);
    assert.match(preview, /\/film\/bb\.jpg\?photo=.+&mark=unmarked-v1/);
    assert.equal(await page.locator('meta[property="og:image"]').getAttribute('content'), preview);
    assert.equal(await page.locator('meta[name="twitter:image"]').getAttribute('content'), preview);
    await page.goBack();
    await selected.locator('.filmstrip [aria-current]').waitFor();
    remove('bb');
    remove('aa');
    await poll(['a', 'b', 'c']);
    await page.locator('.viewer').waitFor({ state: 'hidden' });
    assert.equal(new URL(page.url()).pathname, '/film');
    assert.equal(await page.locator('link[rel="canonical"]').getAttribute('href'), 'https://photos.example/?lang=fr');
    assert.equal(await page.locator('meta[property="og:url"]').getAttribute('content'), 'https://photos.example/?lang=fr');
    assert.equal(await page.locator('[autofocus].shot, [href*="' + link.split('#')[1] + '"]').count(), 0);
    assert.equal((await fetch(base + activeDownload)).status, 404);
    await checkOverviewAndLanguage(page, poll);
    await checkShareHistory(page, poll);
    await page.route(base + path, route => route.fulfill({ status: 503 }), { times: 1 });
    await page.evaluate(() => poll());
    assert.equal(await page.locator('.frame').count(), 3);
    // With placeholders disabled, only populated galleries survive
    // discovery while another gallery is available.
    const links = page.locator('.site-header a.nav__link[aria-current], body > .languages a');
    const destinations = () => links.evaluateAll(nodes => nodes.map(a => a.getAttribute('href')));
    const beforeRemoval = await destinations();
    assert.equal(beforeRemoval.length, 7);
    assert(beforeRemoval.includes('/film') && beforeRemoval.includes(path));
    add('../urban/still');
    await waitForPage('/urban', status => status === 200);
    remove('a');
    remove('b');
    remove('c');
    await poll(null);
    assert.equal(await page.locator('.frame, .shot').count(), 0);
    assert.match(await page.locator('.intro').textContent(), /Pas encore de photos/);
    assert((await destinations()).every(href => href === null));
    assert.equal(await page.locator('[aria-disabled="true"]').count(), 7);
    add('a');
    await poll(['a']);
    assert.deepEqual(await destinations(), beforeRemoval);
    assert.equal(await page.locator('[aria-disabled="true"]').count(), 0);
    for (const href of new Set(beforeRemoval)) assert((await fetch(base + href)).ok);
    remove('../urban/still');
    remove('a');
    await poll([]);
    assert.equal(await page.locator('.frame').count(), placeholders);
    assert.equal(await page.locator('.gallery img[src*="/images/"], .viewer img[src*="/images/"]').count(), 0);
    assert.deepEqual(errors, []);
    for (const request of requests) {
      if (request.resourceType() === 'fetch') assert.equal(request.url(), base + path);
    }
    assert(photos.length);
    for (const type of photos) assert.match(type, /^image\/(webp|avif|jxl)$/);
  } catch (cause) {
    throw new Error(engine.name() + ' gallery updates ' + errors, { cause });
  } finally {
    await browser.close();
  }
}

(async () => {
  for (const engine of [chromium, firefox, webkit]) await check(engine);
})().catch(error => { console.error(error); process.exitCode = 1; });
