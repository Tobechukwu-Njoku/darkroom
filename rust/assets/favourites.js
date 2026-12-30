(() => {
  'use strict';
  const storageKey = 'darkroom.favourites.v1';
  const open = document.querySelector('#show-favourites');
  const dialog = document.querySelector('#favourites');
  if (!dialog.showModal) return;
  const openLabel = open.querySelector('span').textContent;
  const messages = dialog.dataset;
  const limit = Number(messages.limit);
  // The server resolves unsupported, repeated and disabled choices to English.
  const lang = document.documentElement.lang;
  const query = lang === 'en' ? '' : '?lang=' + encodeURIComponent(lang);
  const hearts = document.getElementsByClassName('favourite');
  const list = dialog.querySelector('ol');
  const close = dialog.querySelector('.close');
  const clear = dialog.querySelector('.clear');
  const status = dialog.querySelector('[role="status"]');
  const details = dialog.querySelector('details');
  const form = dialog.querySelector('form');
  let items = [];

  // Storage is untrusted. Build links only from gallery IDs and stable
  // fragments. Never use a stored URL to fetch a preview.
  function read() {
    const raw = localStorage.getItem(storageKey);
    if (!raw) return [];
    let saved;
    try { saved = JSON.parse(raw); } catch { return []; }
    if (!Array.isArray(saved) || saved.length > limit) return [];
    const keys = new Set();
    return saved.filter(item => {
      if (!item || typeof item.key !== 'string' || item.key.length > Number(dialog.dataset.keyLimit) ||
          !/^[a-zA-Z0-9_-]+\.photo-[a-f0-9]{32}(-\d+)?$/.test(item.key) ||
          keys.has(item.key) || typeof item.label !== 'string') return false;
      keys.add(item.key);
      return true;
    });
  }

  // Snapshot only pixels already displayed. A photo still loading or a
  // browser blocking canvas readback leaves a usable text link.
  function snapshot(img) {
    try {
      if (!img.naturalWidth) return '';
      const canvas = document.createElement('canvas');
      const scale = 160 / Math.max(img.naturalWidth, img.naturalHeight);
      canvas.width = Math.max(1, Math.round(img.naturalWidth * scale));
      canvas.height = Math.max(1, Math.round(img.naturalHeight * scale));
      canvas.getContext('2d').drawImage(img, 0, 0, canvas.width, canvas.height);
      return canvas.toDataURL('image/jpeg', 0.75);
    } catch { return ''; }
  }

  function update() {
    open.hidden = false;
    open.setAttribute('aria-label', openLabel + ' (' + items.length + ')');
    open.querySelector('.count').textContent = items.length || '';
    for (const heart of hearts) {
      heart.hidden = false;
      heart.setAttribute('aria-pressed', items.some(item => item.key === heart.dataset.key));
    }
    document.dispatchEvent(new Event('favouriteschange'));
  }

  function save(next) {
    try {
      if (next.length) localStorage.setItem(storageKey, JSON.stringify(next));
      else localStorage.removeItem(storageKey);
    } catch { return false; }
    items = next;
    update();
    return true;
  }

  const failure = messages.failure;
  function toggle(heart) {
    const key = heart.dataset.key;
    let current;
    try { current = read(); } catch { return failure; }
    const rest = current.filter(item => item.key !== key);
    if (rest.length < current.length) return save(rest) ? messages.removed : failure;
    if (rest.length >= limit) return messages.full;
    const shot = heart.closest('.shot');
    const img = shot.querySelector('img');
    const title = document.querySelector('.intro h1').textContent;
    const label = title.slice(0, 80) + ' · ' + (img.alt.trim().slice(0, 100) || key.split('photo-')[1].slice(0, 8));
    rest.push({ key, label, preview: snapshot(img) });
    return save(rest) ? messages.saved : failure;
  }

  function remove(index) {
    if (!save(index === null ? [] : items.filter((_, i) => i !== index))) {
      status.textContent = failure;
      return;
    }
    render();
    (list.querySelectorAll('button')[Math.min(index, items.length - 1)] || close).focus();
  }

  function render() {
    list.replaceChildren();
    form.querySelectorAll('input[name="favourite"]').forEach(input => input.remove());
    clear.hidden = !items.length;
    // Leave a draft accessible if its last photo was withdrawn.
    details.hidden = !items.length && !details.open;
    form.querySelector('[type="submit"]').disabled = !items.length;
    status.textContent = items.length
      ? messages.count.replace('{count}', items.length).replace('{limit}', limit)
      : messages.empty;
    items.forEach(({ key, label, preview }, index) => {
      const row = document.createElement('li');
      const link = document.createElement('a');
      link.href = '/' + key.replace('.', query + '#');
      link.target = '_blank';
      link.rel = 'noopener';
      if (typeof preview === 'string' && /^data:image\/jpeg;base64,[A-Za-z0-9+/]+=*$/.test(preview)) {
        const image = new Image();
        image.alt = '';
        image.src = preview;
        link.append(image);
      }
      link.append(label);
      const position = ' ' + (index + 1) + ', ' + label;
      link.setAttribute('aria-label', messages.item + position);
      const button = document.createElement('button');
      button.type = 'button';
      button.textContent = messages.remove;
      button.setAttribute('aria-label', messages.removeItem + position);
      button.addEventListener('click', () => remove(index));
      row.append(link, button);
      list.append(row);
      const input = document.createElement('input');
      input.type = 'hidden';
      input.name = 'favourite';
      input.value = key;
      form.append(input);
    });
  }

  function refresh(event) {
    let current;
    try { current = read(); } catch {
      if (open.hidden) return;
      current = items;
    }
    const focused = document.activeElement;
    const row = focused.closest('#favourites li');
    const key = row && items[Array.from(list.children).indexOf(row)]?.key;
    if (event?.type === 'gallerychange') {
      const prefix = document.querySelector('.gallery').dataset.gallery + '.';
      const published = new Set(Array.from(hearts, heart => heart.dataset.key));
      items = current.filter(item => !item.key.startsWith(prefix) || published.has(item.key));
      if (items.length === current.length || !save(items)) update();
    } else {
      items = current;
      update();
      if (!dialog.open) return;
    }
    render();
    if (dialog.open && (!focused.isConnected || focused.closest('[hidden]'))) {
      const replacement = list.children[items.findIndex(item => item.key === key)];
      (replacement?.querySelector(focused.localName) || close).focus({ preventScroll: true });
    }
  }

  document.addEventListener('gallerychange', refresh);
  const timers = new WeakMap();
  document.addEventListener('click', event => {
    const heart = event.target.closest('.favourite');
    if (!heart) return;
    const notice = heart.nextElementSibling;
    notice.textContent = toggle(heart);
    clearTimeout(timers.get(heart));
    timers.set(heart, setTimeout(() => { notice.textContent = ''; }, 2500));
  });
  open.addEventListener('click', () => {
    refresh();
    render();
    dialog.showModal();
    dialog.scrollTop = 0;
  });
  clear.addEventListener('click', () => remove(null));
  close.addEventListener('click', () => dialog.close());
  dialog.addEventListener('click', event => {
    if (event.target !== dialog) return;
    const box = dialog.getBoundingClientRect();
    if (event.clientX < box.left || event.clientX > box.right ||
        event.clientY < box.top || event.clientY > box.bottom) dialog.close();
  });
  dialog.addEventListener('close', () => open.focus({ preventScroll: true }));
  window.addEventListener('storage', event => {
    if (!event.key || event.key === storageKey) refresh();
  });
  window.addEventListener('pageshow', refresh);
  refresh();
})();
