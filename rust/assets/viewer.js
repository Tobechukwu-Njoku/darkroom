(() => {
  'use strict';
  const viewer = document.querySelector('.viewer');
  if (!viewer) return;
  const gallery = document.querySelector('.gallery[data-gallery]');
  const labels = viewer.dataset;

  // Scroll snap can change the visible slide without changing :target.
  function visible() {
    const width = viewer.clientWidth;
    return width && viewer.children[Math.round(viewer.scrollLeft / width)];
  }

  // Mount an empty live region first. Only the operation that owns it can
  // clear it, even if an earlier decode finishes on the same slide.
  const status = document.createElement('span');
  status.className = 'photo-loading';
  status.setAttribute('role', 'status');
  let loading, loadingTimer;
  function clearLoading(view) {
    if (loading !== view) return;
    clearTimeout(loadingTimer);
    status.textContent = '';
    status.remove();
    loading = null;
  }
  function showLoading(view, message) {
    if (loading === view) return;
    if (loading) clearLoading(loading);
    loading = view;
    view.shot.append(status);
    loadingTimer = setTimeout(() => {
      if (loading === view && visible() === view.shot) status.textContent = message;
    }, 300);
  }

  // Only copy pixels the gallery already has. drawImage reads the whole
  // selected source, including the sides of a cropped panorama.
  const motion = matchMedia('(prefers-reduced-motion: no-preference)');
  let preview;
  function clearPreview() {
    if (!preview) return;
    clearLoading(preview);
    preview.tile?.removeEventListener('load', paintPreview);
    preview.animation?.cancel();
    preview.layer.remove();
    preview = null;
  }
  function copyPixels(tile, limit) {
    const canvas = document.createElement('canvas');
    const scale = Math.min(1, limit / Math.max(tile.naturalWidth, tile.naturalHeight));
    canvas.width = Math.max(1, Math.round(tile.naturalWidth * scale));
    canvas.height = Math.max(1, Math.round(tile.naturalHeight * scale));
    try {
      canvas.getContext('2d').drawImage(tile, 0, 0, canvas.width, canvas.height);
    } catch {
      return;
    }
    return canvas;
  }
  function previewTile(shot, img) {
    // The return link identifies the exact occurrence, even after a swipe
    // leaves the fragment pointing at a different photo.
    const link = document.getElementById(shot.querySelector('.close').hash.slice(1));
    const tile = link?.querySelector('img');
    if (tile && link.hash === '#' + shot.id && tile.src === img.src) return tile;
  }
  const readyTile = tile => tile?.complete && tile.naturalWidth && tile.currentSrc !== tile.src;
  function paintPreview() {
    const { tile, img, layer } = preview;
    if (img.complete || !readyTile(tile)) return;
    const canvas = copyPixels(tile, 640);
    if (!canvas) return;
    layer.className = 'preview';
    layer.setAttribute('aria-hidden', 'true');
    layer.append(canvas);
    img.parentElement.after(layer);
  }
  function previewVisible() {
    const shot = visible();
    if (preview && preview.shot === shot) return;
    clearPreview();
    if (!shot) return;
    const img = shot.querySelector('picture img');
    if (img.complete) return;
    const tile = previewTile(shot, img);
    preview = { shot, tile, img, layer: document.createElement('div') };
    showLoading(preview, labels.loadingPhoto);
    if (!tile) return;
    if (tile.complete) paintPreview();
    else tile.addEventListener('load', paintPreview, { once: true });
  }
  viewer.addEventListener('load', async event => {
    const view = preview;
    if (view?.img !== event.target) return;
    try {
      await view.img.decode();
      clearLoading(view);
      if (preview === view && view.layer.isConnected && !view.shot.matches('.magnified') && motion.matches) {
        view.animation = view.layer.animate({ opacity: [1, 0] }, 120);
        await view.animation.finished;
      }
    } catch {
      // Source selection can change during decode.
    } finally {
      if (preview === view) clearPreview();
    }
  }, true);
  for (const type of ['error', 'abort']) {
    viewer.addEventListener(type, event => {
      if (preview?.img === event.target) clearPreview();
    }, true);
  }
  viewer.addEventListener('scroll', previewVisible);
  viewer.addEventListener('focusin', previewVisible);
  window.addEventListener('hashchange', previewVisible);
  window.addEventListener('pageshow', previewVisible);
  window.addEventListener('resize', previewVisible);
  window.addEventListener('pagehide', clearPreview);

  // Put just the outgoing pixels in the destination's photo row before
  // native fragment navigation. Never intercept the link or a snap scroll.
  let fade;
  function clearFade() {
    if (!fade) return;
    fade.animation?.cancel();
    fade.layer.remove();
    fade = null;
  }
  async function crossfade(next) {
    clearFade();
    const shot = visible();
    if (!motion.matches || !motion.addEventListener || !viewer.animate ||
        !shot || shot === next || shot.matches('.magnified')) return;
    const img = shot.querySelector('picture img');
    if (!img.complete || !img.naturalWidth) return;
    // Start before the jump, which can happen after the next animation
    // frame. Never wait for a download or fade into an empty frame.
    const target = next.querySelector('picture img');
    if (target.complete ? !target.naturalWidth : !readyTile(previewTile(next, target))) return;
    const canvas = copyPixels(img, 2048);
    if (!canvas) return;
    const layer = document.createElement('div');
    layer.className = 'crossfade';
    layer.setAttribute('aria-hidden', 'true');
    layer.style.setProperty('--r', shot.style.getPropertyValue('--r'));
    layer.append(canvas);
    next.querySelector('.controls').before(layer);
    fade = { next, layer };
    try {
      fade.animation = layer.animate({ opacity: [1, 0] }, { duration: 160, fill: 'forwards' });
      await fade.animation.finished;
    } catch {
      // Interrupted navigation or unavailable animation support.
    } finally {
      if (fade?.layer === layer) clearFade();
    }
  }
  function checkFade() {
    if (fade && visible() !== fade.next) clearFade();
  }
  viewer.addEventListener('scroll', checkFade);
  window.addEventListener('hashchange', checkFade);
  window.addEventListener('resize', clearFade);
  window.addEventListener('pagehide', clearFade);
  document.addEventListener('visibilitychange', clearFade);
  motion.addEventListener?.('change', () => {
    if (motion.matches) return;
    clearFade();
    preview?.animation?.cancel();
  });

  function rememberGallery() {
    const id = gallery?.dataset.gallery;
    if (!id || id.length > 256) return;
    const key = 'darkroom.positions.v1';
    const limit = 12;
    const valid = value => value === null ||
      (typeof value === 'string' && /^photo-[a-f0-9]{32}(-\d{1,10})?$/.test(value));
    function read() {
      const raw = localStorage.getItem(key);
      if (!raw || raw.length > 8192) return [];
      let entries;
      try { entries = JSON.parse(raw); } catch { return []; }
      if (!Array.isArray(entries) || entries.length > limit) return [];
      return entries.filter(e => e && typeof e.id === 'string' && /^[\w-]{1,256}$/.test(e.id) &&
        valid(e.photo) && valid(e.anchor) && Number.isFinite(e.offset) && e.offset >= 0 && e.offset <= 1)
        .map(({ id, photo, anchor, offset }) => ({ id, photo, anchor, offset }));
    }

    // Use only this gallery's rendered links. The same gallery can appear
    // at home, at its named path and on a shared photo page.
    const tile = photo => photo && gallery.querySelector('.frame[href="#' + photo + '"]');
    let last, resume, changed = false;
    function current() {
      const shot = visible();
      if (shot) {
        resume?.remove();
        last = shot.id;
        changed = true;
      }
    }

    // Track the tile nearest the viewport centre independently of the
    // last full view. The fraction is 0 on entry and 1 on leaving the
    // viewport, so the same point survives a different tile size.
    function position() {
      const shot = visible();
      if (shot) return { anchor: shot.id, offset: 0.5 };
      let anchor = null, offset = 0;
      if (scrollY > 0) {
        for (const frame of gallery.querySelectorAll('.frame')) {
          const { top, height } = frame.getBoundingClientRect();
          const fraction = (innerHeight - top) / (innerHeight + height);
          if (Math.abs(fraction - 0.5) < Math.abs(offset - 0.5)) {
            anchor = frame.hash.slice(1);
            offset = fraction;
          }
        }
      }
      return { anchor, offset };
    }
    function save() {
      if (!changed || document.prerendering) return;
      try {
        const entries = read().filter(e => e.id !== id);
        const { anchor, offset } = position();
        const photo = visible()?.id || last || null;
        if (anchor || photo) entries.unshift({ id, photo, anchor, offset });
        if (entries.length) localStorage.setItem(key, JSON.stringify(entries.slice(0, limit)));
        else localStorage.removeItem(key);
        changed = false;
      } catch { /* Storage may be unavailable or full. */ }
    }

    // Never race native history restoration, a deep link or someone
    // already interacting while the page loads. Leave focus and URL alone.
    let interrupted = location.href.includes('#');
    const interrupt = () => { interrupted = true; };
    for (const event of ['pointerdown', 'wheel', 'keydown', 'focusin']) {
      window.addEventListener(event, interrupt, { once: true, passive: true });
    }
    window.addEventListener('scroll', () => { interrupted = changed = true; });
    // The controls can be ready for a keyboard close before hashchange.
    viewer.addEventListener('focusin', current);
    viewer.addEventListener('scroll', current);
    window.addEventListener('hashchange', () => {
      interrupted = true;
      current();
    });
    window.addEventListener('pagehide', save);
    document.addEventListener('visibilitychange', () => { if (document.hidden) save(); });
    document.addEventListener('gallerychange', () => {
      if (last && !tile(last)) {
        last = null;
        changed = true;
      }
      current();
      if (!resume?.isConnected) return;
      const frame = tile(resume.hash.slice(1));
      if (frame) resume.textContent = labels.resumePhoto + ' ' + frame.id.slice('tile-'.length);
      else resume.remove();
    });

    function restore() {
      let saved;
      try { saved = read().find(e => e.id === id); } catch { return; }
      current();
      if (!saved || viewer.clientWidth) return;
      const previous = tile(saved.photo);
      // A visitor can open and close a newer photo before pageshow.
      if (previous && !last) last = previous.hash.slice(1);
      if (interrupted || scrollY || location.href.includes('#') || viewer.querySelector('[autofocus]') ||
          performance.getEntriesByType('navigation')[0]?.type !== 'navigate') return;
      if (previous) {
        resume = document.createElement('a');
        resume.className = 'resume';
        resume.href = previous.hash;
        resume.textContent = labels.resumePhoto + ' ' + previous.id.slice('tile-'.length);
        gallery.prepend(resume);
      }
      const frame = tile(saved.anchor);
      if (frame) {
        const { top, height } = frame.getBoundingClientRect();
        window.scrollBy(0, top - innerHeight + saved.offset * (innerHeight + height));
      }
    }
    window.addEventListener('pageshow', event => {
      if (event.persisted) return;
      if (document.prerendering) document.addEventListener('prerenderingchange', restore, { once: true });
      else restore();
    }, { once: true });
  }
  rememberGallery();

  let active, drag, gesture, tap;
  const failed = new Set();
  const label = button => {
    const name = button.closest('.magnified') ? labels.resetZoom : labels.zoomIn;
    button.title = name;
    button.setAttribute('aria-label', name);
  };
  function addZoom(counter) {
    const button = document.createElement('button');
    button.className = 'zoom';
    button.type = 'button';
    const img = counter.closest('.shot').querySelector('img');
    button.disabled = !img.naturalWidth;
    button.setAttribute('aria-keyshortcuts', '+ - 0');
    button.innerHTML = '<svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><circle cx="10" cy="10" r="7"/><path d="M15 15L21 21M7 10H13"/><path class="plus" d="M10 7V13"/></svg>';
    counter.after(button);
    label(button);
  }
  viewer.addEventListener('load', ({ target }) => {
    if (!target.matches('picture img')) return;
    target.closest('.shot').querySelector('.zoom').disabled = false;
    // The zoom delay may have elapsed while the fitted pixels were arriving.
    if (active?.img === target && !active.timer && !active.original) upgrade(active);
  }, true);

  // naturalWidth is density corrected for width descriptors. Read the
  // actual selected pixel width from the server's generated candidate list.
  function selectedWidth(img) {
    for (const source of img.parentElement.querySelectorAll('source')) {
      for (const item of source.srcset.split(', ')) {
        const [url, width] = item.split(' ');
        if (new URL(url, location.href).href === img.currentSrc) return parseInt(width, 10);
      }
    }
    return 0;
  }

  function needsDetail(view) {
    const { img, fit, scale } = view;
    if (!img.dataset.zoom || scale <= 1 || !img.complete || !img.naturalWidth) return false;
    const [width, height, bytes] = img.dataset.zoom.split(' ').map(Number);
    const small = matchMedia('(any-pointer: coarse), (max-width: 768px)').matches;
    if (!(width * height <= (small ? 12000000 : 24000000) &&
          Math.max(width, height) <= 8192 && bytes <= (small ? 8 : 16) * 1048576)) return false;
    const pixels = selectedWidth(img);
    return pixels > 0 && pixels < width && pixels < fit.width * scale * devicePixelRatio;
  }

  async function upgrade(view) {
    if (active !== view || visible() !== view.shot || !needsDetail(view)) return;
    const url = new URL(view.img.src);
    const params = url.searchParams;
    const original = params.has('original') && params.has('v');
    const webp = params.get('format') === 'webp' && /^[a-f0-9]{64}$/.test(params.get('hash'));
    if (url.origin !== location.origin || !url.pathname.startsWith('/images/') ||
        (!original && !webp) || params.getAll('photo').at(-1) !== view.shot.id.split('-')[1] ||
        failed.has(url.href)) return;
    const image = new Image();
    view.original = image;
    image.alt = '';
    image.src = url.href;
    showLoading(view, labels.loadingDetail);
    try {
      await image.decode();
    } catch {
      view.original = null;
      if (active === view) failed.add(url.href);
      return;
    } finally {
      clearLoading(view);
    }
    if (active !== view) return;
    // Moving a decoded img into a picture can start source selection again.
    const layer = document.createElement('div');
    layer.className = 'detail';
    layer.setAttribute('aria-hidden', 'true');
    layer.append(image);
    view.layer = layer;
    if (visible() === view.shot && needsDetail(view)) view.shot.append(layer);
  }

  // Detail depends on the fitted width and zoom scale, never the pan offset.
  function refreshDetail(view) {
    clearTimeout(view.timer);
    if (view.layer) {
      if (!needsDetail(view)) view.layer.remove();
      else if (!view.layer.isConnected) view.shot.append(view.layer);
    } else if (view.original) {
      // Resetting the zoom keeps an in-flight request reusable.
      if (needsDetail(view)) showLoading(view, labels.loadingDetail);
      else clearLoading(view);
    } else if (view.img.dataset.zoom) {
      view.timer = setTimeout(() => {
        view.timer = null;
        upgrade(view);
      }, 120);
    }
  }

  function fitPhoto() {
    if (!active) return;
    clearLoading(active);
    const { shot, layer, timer } = active;
    clearTimeout(timer);
    layer?.remove();
    active.scale = 1;
    active.x = active.y = 0;
    shot.classList.remove('magnified');
    shot.style.removeProperty('--zoom');
    label(shot.querySelector('.zoom'));
  }

  function leave() {
    fitPhoto();
    active?.original?.removeAttribute('src');
    active = drag = gesture = tap = null;
  }
  viewer.addEventListener('scroll', () => {
    if (active && active.shot !== visible()) leave();
  });
  window.addEventListener('hashchange', () => {
    if (!active || visible() !== active.shot) leave();
  });
  window.addEventListener('resize', leave);
  window.addEventListener('pagehide', leave);

  // Keep the chosen point under the cursor (or moving pinch midpoint).
  // A dimension smaller than the viewport always stays centred.
  const bound = (offset, extra) => {
    const limit = Math.max(0, extra / 2);
    return Math.max(-limit, Math.min(limit, offset));
  };
  function change(scale, point, dx = 0, dy = 0) {
    const shot = visible();
    if (!shot) return;
    if (active && active.shot !== shot) leave();
    // Balanced keyboard steps can round to just above 1 and trap the arrow keys.
    if (scale <= 1 + 1e-12) return fitPhoto();
    clearFade();
    if (!active) {
      const img = shot.querySelector('img');
      const fit = img.getBoundingClientRect();
      if (!fit.width || !fit.height) return;
      active = { shot, img, fit, frame: img.parentElement.getBoundingClientRect(), scale: 1, x: 0, y: 0 };
    }
    const { fit, frame, x, y } = active;
    scale = Math.min(6, scale);
    const factor = scale / active.scale;
    const px = point ? point.x - frame.left - frame.width / 2 : 0;
    const py = point ? point.y - frame.top - frame.height / 2 : 0;
    active.x = bound(px + dx + (x - px) * factor, fit.width * scale - frame.width);
    active.y = bound(py + dy + (y - py) * factor, fit.height * scale - frame.height);
    shot.style.setProperty('--zoom', `translate(${active.x}px,${active.y}px) scale(${scale})`);
    if (active.scale === 1) {
      shot.classList.add('magnified');
      label(shot.querySelector('.zoom'));
    }
    if (scale !== active.scale) {
      active.scale = scale;
      refreshDetail(active);
    }
  }

  const scale = () => active?.scale || 1;
  const toggle = point => change(scale() > 1 ? 1 : 2, point);
  const photo = e => !exhibition && e.target.matches('picture img') && e.target.closest('.shot') === visible();
  const modified = e => e.ctrlKey || e.metaKey || e.altKey;
  // Match the CSS gate. Without timelines only fragment navigation
  // exposes the right controls, so follow the existing wrapping links.
  const nativeScroll = CSS.supports('view-timeline: --photo x') && CSS.supports('animation-timeline: --photo');
  function stepPhoto(delta) {
    visible()?.querySelector(delta > 0 ? '.next' : '.prev')?.click();
  }
  if (!nativeScroll) {
    // Back can restore the fragment but leave the hidden scroller at
    // the last photo. Only the target has focusable controls here.
    window.addEventListener('hashchange', () => {
      const shot = viewer.querySelector(':target')?.closest('.shot');
      if (shot && shot !== visible()) {
        viewer.scrollLeft = Array.prototype.indexOf.call(viewer.children, shot) * viewer.clientWidth;
      }
    });
  }

  // Keep the fitted picture in place while the controls fade.
  let playing, interval, idle, exhibition;
  function reveal() {
    clearTimeout(idle);
    viewer.classList.remove('idle');
    if (exhibition && !playing) return;
    idle = setTimeout(() => {
      if (!viewer.clientWidth || viewer.querySelector('dialog[open]')) return;
      if (!playing && viewer.querySelector('.close:focus-visible, .controls :focus-visible, .filmstrip :focus-visible')) return;
      viewer.classList.add('idle');
    }, playing ? 2000 : 4000);
  }
  function showPhoto() {
    // Slideshow advances also move focus and change the fragment.
    if (!playing) reveal();
  }
  window.addEventListener('pageshow', showPhoto);
  window.addEventListener('hashchange', showPhoto);
  viewer.addEventListener('focusin', showPhoto);
  // WebKit can report a pointer move at the last tap position when a
  // slide changes under it. Keep the exhibition dark until real input.
  let pointer;
  viewer.addEventListener('pointermove', e => {
    if (!exhibition || pointer?.x !== e.x || pointer.y !== e.y) reveal();
    pointer = { x: e.x, y: e.y };
  });
  // A touch click can be hit-tested again after reveal() or pause() has
  // put a control under the finger. Capture the original target first.
  let idleTouch;
  viewer.addEventListener('pointerdown', e => {
    pointer = { x: e.x, y: e.y };
    idleTouch = e.pointerType === 'touch' && viewer.classList.contains('idle') ? e.target : null;
    reveal();
  }, true);
  viewer.addEventListener('click', e => {
    const target = idleTouch;
    idleTouch = null;
    reveal();
    // Keyboard and assistive clicks have no tap count. A swipe or pinch
    // may have left a touch without a corresponding click.
    if (!target || !e.detail || target === e.target) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    target.closest('.close')?.click();
  }, true);
  viewer.addEventListener('wheel', reveal, { passive: true });
  viewer.addEventListener('scroll', e => {
    if (e.target.matches('.legend p')) reveal();
  }, true);
  document.addEventListener('keydown', () => {
    if (viewer.clientWidth) reveal();
  });

  let copiedTimer;
  function clearCopied() {
    clearTimeout(copiedTimer);
    const notice = viewer.querySelector('.share-status:not(:empty)');
    if (notice) notice.textContent = '';
  }
  viewer.addEventListener('click', async e => {
    const link = e.target.closest('.permalink');
    if (!link || e.defaultPrevented || e.button || modified(e) || e.shiftKey) return;
    e.preventDefault();
    // Resolve the root-relative permalink without inheriting URL credentials.
    const url = new URL(link.getAttribute('href'), location.origin).href;
    const status = link.parentElement.querySelector('.share-status');
    clearCopied();
    if (navigator.share) {
      try {
        await navigator.share({ url });
        return;
      } catch (error) {
        if (error?.name === 'AbortError' || !link.isConnected) return;
      }
    }
    try {
      await navigator.clipboard.writeText(url);
    } catch {
      if (link.isConnected) window.prompt(labels.copy, url);
      return;
    }
    if (!link.isConnected) return;
    reveal();
    status.textContent = labels.copied;
    copiedTimer = setTimeout(clearCopied, 2000);
  });

  viewer.addEventListener('click', e => {
    if (e.target.closest('.zoom')) toggle();
  });
  viewer.addEventListener('dblclick', e => {
    if (photo(e) && !modified(e)) toggle(e);
  });
  let wheelEnd, travel = 0;
  viewer.addEventListener('wheel', e => {
    if (!nativeScroll && !exhibition && !modified(e) && !e.shiftKey && scale() === 1 &&
        !e.target.closest('.filmstrip, dialog') && Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
      e.preventDefault();
      // Consume the inertial tail of a trackpad swipe as one movement.
      clearTimeout(wheelEnd);
      wheelEnd = setTimeout(() => { travel = 0; }, 180);
      if (travel !== null) {
        travel += e.deltaX * (e.deltaMode ? 40 : 1);
        if (Math.abs(travel) >= 40) {
          stepPhoto(travel);
          travel = null;
        }
      }
      return;
    }
    if (modified(e) || e.shiftKey || !photo(e) || Math.abs(e.deltaX) >= Math.abs(e.deltaY)) return;
    e.preventDefault();
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? innerHeight : 1;
    change(scale() * Math.exp(-e.deltaY * unit * 0.002), e);
  }, { passive: false });
  document.addEventListener('keydown', e => {
    if (exhibition || modified(e) || e.defaultPrevented || !visible() || document.querySelector('dialog[open]')) return;
    const step = Math.SQRT2;
    switch (e.key) {
      case '+': case '=': change(scale() * step); break;
      case '-': change(scale() / step); break;
      case '0': fitPhoto(); break;
      default: {
        // After a reverse native scroll, Tab can skip the visible
        // controls because the focused fragment follows them in the DOM.
        if (e.key === 'Tab' && !e.shiftKey && e.target.matches('.shot, .shot-alias') &&
            !visible().contains(e.target)) {
          const close = visible().querySelector('.close');
          close.focus({ preventScroll: true });
          if (document.activeElement !== close) return;
          break;
        }
        if (scale() === 1) {
          if (nativeScroll || e.shiftKey || !['ArrowLeft', 'ArrowRight'].includes(e.key)) return;
          stepPhoto(e.key === 'ArrowRight' ? 1 : -1);
          break;
        }
        const pan = { ArrowLeft: [60, 0], ArrowRight: [-60, 0], ArrowUp: [0, 60], ArrowDown: [0, -60] };
        if (!Object.hasOwn(pan, e.key)) return;
        change(scale(), null, ...pan[e.key]);
      }
    }
    e.preventDefault();
  });

  viewer.addEventListener('dragstart', e => {
    if (photo(e)) e.preventDefault();
  });
  viewer.addEventListener('pointerdown', e => {
    if (e.pointerType === 'touch' || e.button || scale() === 1 || !photo(e)) return;
    e.target.setPointerCapture(e.pointerId);
    drag = e;
  });
  viewer.addEventListener('pointermove', e => {
    if (drag?.pointerId !== e.pointerId || scale() === 1) return;
    change(scale(), null, e.x - drag.x, e.y - drag.y);
    drag = e;
  });
  viewer.addEventListener('lostpointercapture', () => { drag = null; });

  // Prefer scroll snap for single-finger fitted swipes. Only take a pinch
  // that starts on a photograph, never one on a zoomed browser page.
  function position([a, b = a]) {
    return {
      x: (a.clientX + b.clientX) / 2, y: (a.clientY + b.clientY) / 2,
      distance: Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY),
    };
  }
  viewer.addEventListener('touchstart', e => {
    if (e.touches.length === 1) {
      gesture = photo(e) && !(window.visualViewport?.scale > 1)
        ? { ...position(e.touches), start: e.timeStamp, shot: visible() } : null;
    } else if (gesture && e.touches.length === 2) {
      e.preventDefault();
      gesture = position(e.touches);
      tap = null;
    } else {
      gesture = null;
    }
  }, { passive: false });
  viewer.addEventListener('touchmove', e => {
    if (!gesture) return;
    const p = position(e.touches);
    const dx = p.x - gesture.x, dy = p.y - gesture.y;
    if (e.touches.length === 1) {
      // Measure tap drift from the original contact, not the previous
      // event. Once a pan starts, subsequent moves use incremental deltas.
      if (gesture.shot && Math.hypot(dx, dy) <= 8) {
        if (scale() > 1) e.preventDefault();
        return;
      }
      tap = null;
      if (scale() === 1) {
        if (!nativeScroll && gesture.shot && Math.abs(dx) > Math.abs(dy)) {
          e.preventDefault();
          gesture.swipe = true;
          return;
        }
        gesture = null;
        return;
      }
    }
    e.preventDefault();
    const ratio = gesture.distance ? p.distance / gesture.distance : 1;
    change(scale() * ratio, gesture, dx, dy);
    gesture = p;
  }, { passive: false });
  viewer.addEventListener('touchend', e => {
    if (!gesture) return;
    if (e.touches.length) {
      gesture = position(e.touches);
      return;
    }
    if (gesture.swipe) {
      e.preventDefault();
      const dx = gesture.x - e.changedTouches[0].clientX;
      if (gesture.shot === visible() && Math.abs(dx) >= 40) stepPhoto(dx);
    } else if (gesture.shot === visible() && e.timeStamp - gesture.start < 300) {
      if (tap && tap.shot === gesture.shot && e.timeStamp - tap.start < 350 &&
          Math.hypot(tap.x - gesture.x, tap.y - gesture.y) < 32) {
        e.preventDefault();
        toggle(gesture);
        tap = null;
      } else {
        tap = gesture;
      }
    }
    gesture = null;
  }, { passive: false });
  viewer.addEventListener('touchcancel', () => { gesture = tap = null; });

  viewer.addEventListener('click', e => {
    if (e.defaultPrevented || e.button || modified(e) || e.shiftKey) return;
    const link = e.target.closest('a[href^="#"]');
    if (!link) return;
    const next = document.getElementById(link.hash.slice(1));
    if (next?.parentElement === viewer) crossfade(next);
    else clearFade();
  });

  // Keep the controls on each shot, like Next and Close. Swiping does not
  // necessarily change the URL, and the viewer can open without a fragment.
  function button(name, icon, title) {
    const control = document.createElement('button');
    control.className = name;
    control.type = 'button';
    control.innerHTML = '<svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">' + icon + '</svg>';
    setLabel(control, title);
    return control;
  }
  function setLabel(control, title) {
    control.title = title;
    control.setAttribute('aria-label', title);
  }
  function textButton(name, text) {
    const control = document.createElement('button');
    control.type = 'button';
    control.className = name;
    control.textContent = text;
    return control;
  }
  const fullscreen = document.fullscreenEnabled && viewer.requestFullscreen && document.exitFullscreen;
  function enhance(shot) {
    const legend = shot.querySelector('.legend');
    addZoom(legend.querySelector('span'));
    if (viewer.childElementCount < 2) return;
    legend.append(button('play', '<path d="M6 3v18l14-9Z"/><path d="M5 4h5v16H5zm9 0h5v16h-5z"/>', labels.play));
    if (fullscreen) legend.append(button('fullscreen', '<path fill="none" stroke="currentColor" stroke-width="2" d="M4 10V4h6m4 0h6v6m0 4v6h-6m-4 0H4v-6"/>',
      document.fullscreenElement === viewer ? labels.exitFullscreen : labels.fullscreen));
    const thumbnails = button('thumbnails', '<path fill="none" stroke="currentColor" stroke-width="1.7" d="M1 6h5v12H1zM9.5 6h5v12h-5zM18 6h5v12h-5z"/>', labels.show);
    thumbnails.setAttribute('aria-expanded', 'false');
    legend.append(thumbnails);
    const start = textButton('exhibit', labels.exhibition);
    setLabel(start, labels.start);
    legend.append(start);
  }
  for (const shot of viewer.children) enhance(shot);

  // One strip follows the visible slide. Keep the grid button in reach
  // even when the nearby links need to scroll horizontally.
  const strip = document.createElement('nav');
  strip.className = 'filmstrip';
  strip.setAttribute('aria-label', labels.nearby);
  const nearby = document.createElement('div');
  nearby.className = 'nearby';
  const expand = button('show-grid', '<path d="M2 2h8v8H2zM14 2h8v8h-8zM2 14h8v8H2zM14 14h8v8h-8z"/>', labels.showAll);
  expand.setAttribute('aria-haspopup', 'dialog');
  strip.append(expand, nearby);
  // Closing the viewer or starting an exhibition only detaches the strip.
  // Only the visitor's toggle changes the preference for this document.
  let showThumbnails = true;
  function updateThumbnail(link, shot) {
    const saved = shot.querySelector('.favourite')?.getAttribute('aria-pressed') === 'true';
    link.classList.toggle('saved-thumbnail', saved);
    link.setAttribute('aria-label', link.dataset.thumbnailLabel + (saved ? ', ' + labels.saved : ''));
  }
  document.addEventListener('favouriteschange', () => {
    for (const link of viewer.querySelectorAll('a[data-thumbnail-label]')) {
      updateThumbnail(link, document.getElementById(link.hash.slice(1)));
    }
  });
  function thumbnail(shot, index) {
    const link = document.createElement('a');
    link.href = '#' + shot.id;
    link.textContent = index + 1;
    const tile = document.getElementById(shot.querySelector('.close').hash.slice(1));
    link.dataset.thumbnailLabel = tile.getAttribute('aria-label');
    updateThumbnail(link, shot);
    return link;
  }
  function loadThumbnail(link, shot) {
    const tile = document.getElementById(shot.querySelector('.close').hash.slice(1));
    const img = tile.querySelector('img');
    const loaded = img.naturalWidth ? img : shot.querySelector('picture img');
    if (loaded.naturalWidth) {
      const canvas = copyPixels(loaded, 160);
      if (canvas) link.replaceChildren(canvas);
    } else {
      // Published copies are in ascending order. Never request the
      // viewer's fallback, which can be an original.
      const source = tile.querySelector('source[type="image/webp"]') || tile.querySelector('source');
      if (source) {
        const thumb = new Image();
        thumb.alt = '';
        thumb.fetchPriority = 'low';
        thumb.hidden = true;
        thumb.addEventListener('load', () => {
          if (thumb.parentElement !== link) return;
          thumb.hidden = false;
          link.replaceChildren(thumb);
        });
        link.append(thumb);
        thumb.src = source.srcset.split(' ')[0];
      }
    }
  }
  function centreCurrent() {
    const current = strip.querySelector('[aria-current]');
    if (current) nearby.scrollLeft = current.offsetLeft + (current.offsetWidth - nearby.clientWidth) / 2;
  }
  function moveStrip(shot) {
    const old = strip.parentElement;
    if (old === shot) return;
    if (old) {
      closeGrid(false);
      const toggle = old.querySelector('.thumbnails');
      toggle.setAttribute('aria-expanded', 'false');
      setLabel(toggle, labels.show);
      strip.remove();
    }
    const links = new Map(Array.from(nearby.children, link => [link.hash, link]));
    nearby.replaceChildren();
    const count = viewer.childElementCount;
    const index = shot && Math.round(viewer.scrollLeft / viewer.clientWidth);
    const start = Math.max(0, Math.min(index - 3, count - 7));
    for (let i = start; shot && i < Math.min(start + 7, count); i++) {
      const target = viewer.children[i];
      let link = links.get('#' + target.id);
      if (!link) {
        link = thumbnail(target, i);
        loadThumbnail(link, target);
      }
      links.delete(link.hash);
      if (target === shot) link.setAttribute('aria-current', 'true');
      else link.removeAttribute('aria-current');
      nearby.append(link);
    }
    for (const link of links.values()) link.querySelector('img')?.removeAttribute('src');
    if (shot) {
      const toggle = shot.querySelector('.thumbnails');
      toggle.setAttribute('aria-expanded', 'true');
      setLabel(toggle, labels.hide);
      shot.append(strip);
      centreCurrent();
    }
    // Adding or removing the row changes the fitted bounds for zoom and pan.
    if (active && active.shot === visible()) {
      const previousWidth = active.fit.width;
      active.shot.classList.remove('magnified');
      active.fit = active.img.getBoundingClientRect();
      active.frame = active.img.parentElement.getBoundingClientRect();
      if (scale() > 1) {
        active.shot.classList.add('magnified');
        change(active.scale);
        if (active.fit.width !== previousWidth) refreshDetail(active);
      }
    }
  }
  function followStrip() {
    moveStrip(showThumbnails && !exhibition && viewer.childElementCount > 1 ? visible() || null : null);
  }
  viewer.addEventListener('scroll', followStrip);
  // A shared link can focus the first shot before pageshow, without scrolling.
  viewer.addEventListener('focusin', e => {
    if (e.target.closest('.shot') === visible()) followStrip();
  });
  window.addEventListener('resize', centreCurrent);
  window.addEventListener('hashchange', followStrip);
  window.addEventListener('pageshow', followStrip);
  window.addEventListener('pagehide', () => moveStrip(null));
  viewer.addEventListener('click', e => {
    if (!e.target.closest('.thumbnails') || exhibition || !visible()) return;
    showThumbnails = !showThumbnails;
    followStrip();
    if (!e.detail) strip.querySelector('[aria-current]')?.focus({ preventScroll: true });
  });
  strip.addEventListener('keydown', e => {
    if (modified(e)) return;
    if (e.key === 'Escape') {
      const toggle = strip.parentElement.querySelector('.thumbnails');
      toggle.click();
      toggle.focus({ preventScroll: true });
      e.preventDefault();
    } else if (e.target.matches('a') && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
      const link = e.key === 'ArrowLeft' ? e.target.previousElementSibling : e.target.nextElementSibling;
      link?.focus();
      e.preventDefault();
    }
  });

  // The modal belongs to the visible slide so it works in fullscreen
  // without adding a snap point. Only visible links own preview pixels.
  const overview = document.createElement('dialog');
  overview.className = 'overview';
  const heading = document.createElement('h2');
  heading.id = 'overview-title';
  heading.textContent = labels.all;
  overview.setAttribute('aria-labelledby', heading.id);
  const back = textButton('back-to-photo', labels.back);
  const grid = document.createElement('div');
  grid.className = 'photo-grid';
  overview.append(heading, back, grid);
  expand.hidden = !overview.showModal || !window.IntersectionObserver;
  let previews;
  function closeGrid(restore = true) {
    if (!overview.open) return;
    previews.disconnect();
    overview.close();
    overview.remove();
    for (const img of grid.querySelectorAll('img')) img.removeAttribute('src');
    grid.replaceChildren();
    if (restore) expand.focus({ preventScroll: true });
    reveal();
  }
  function revealGridLink(link) {
    link.focus({ preventScroll: true });
    grid.scrollTop = link.offsetTop + (link.offsetHeight - grid.clientHeight) / 2;
  }
  function openGrid() {
    const current = visible();
    if (!current || current !== strip.parentElement || exhibition) return;
    previews = new IntersectionObserver((entries, observer) => {
      if (!overview.open || observer !== previews) return;
      for (const { target, isIntersecting } of entries) {
        if (isIntersecting) {
          loadThumbnail(target, document.getElementById(target.hash.slice(1)));
        } else if (target.firstElementChild) {
          target.querySelector('img')?.removeAttribute('src');
          target.textContent = target.dataset.number;
        }
      }
    }, { root: grid });
    for (const [index, shot] of Array.from(viewer.children).entries()) {
      const link = thumbnail(shot, index);
      link.dataset.number = index + 1;
      if (shot === current) link.setAttribute('aria-current', 'true');
      grid.append(link);
      previews.observe(link);
    }
    current.append(overview);
    overview.showModal();
    revealGridLink(grid.querySelector('[aria-current]'));
  }
  expand.addEventListener('click', openGrid);
  back.addEventListener('click', () => closeGrid());
  overview.addEventListener('cancel', e => {
    e.preventDefault();
    closeGrid();
  });
  // Back can change :target without scrolling to a slide that was inert
  // behind the modal. Restore that destination before following the strip.
  let overviewRetarget;
  window.addEventListener('hashchange', event => {
    const internal = overviewRetarget;
    overviewRetarget = null;
    if (internal && event.oldURL === internal.from && event.newURL === internal.to) return;
    if (!overview.open) return;
    closeGrid(false);
    const target = document.querySelector(':target') || viewer.querySelector('[autofocus]');
    const shot = target?.closest('.shot');
    if (shot) shot.scrollIntoView({ inline: 'start' });
    target?.focus({ preventScroll: true });
  }, true);
  grid.addEventListener('click', e => {
    const link = e.target.closest('a');
    if (!link || e.defaultPrevented || e.button || modified(e) || e.shiftKey) return;
    // Let the same fragment navigation as the strip select and focus
    // another shot. Returning to this one should keep its zoom and URL.
    if (link.hasAttribute('aria-current')) e.preventDefault();
    closeGrid();
  });
  grid.addEventListener('keydown', e => {
    if (modified(e) || !e.target.matches('a')) return;
    const columns = getComputedStyle(grid).gridTemplateColumns.split(' ').length;
    const index = Number(e.target.dataset.number) - 1;
    const last = grid.childElementCount - 1;
    const destinations = {
      ArrowLeft: index - 1, ArrowRight: index + 1, ArrowUp: index - columns,
      ArrowDown: index + columns, Home: 0, End: last,
    };
    if (!Object.hasOwn(destinations, e.key)) return;
    e.preventDefault();
    const link = grid.children[destinations[e.key]];
    if (link) link.focus();
  });
  window.addEventListener('resize', () => {
    const focused = grid.querySelector(':focus');
    if (focused) revealGridLink(focused);
  });

  // Move one pair of controls with the show. Keep the ordinary controls
  // out of the tab order, including the Close link behind the photo.
  const panel = document.createElement('div');
  panel.className = 'exhibition-controls';
  const playback = textButton('play', labels.pause);
  const exit = textButton('end-exhibition', labels.exit);
  exit.setAttribute('aria-keyshortcuts', 'Escape');
  panel.append(playback, exit);

  function endExhibition(leavingPage = false) {
    if (!exhibition) return;
    const { requested } = exhibition;
    pause();
    exhibition = null;
    panel.remove();
    viewer.classList.remove('exhibition');
    const shot = visible();
    if (shot && !leavingPage) {
      followStrip();
      // The scroll timeline can still hide the controls for one frame.
      // Give focus back synchronously, before the next keyboard action.
      const start = shot.querySelector('.exhibit');
      start.style.visibility = 'visible';
      start.focus({ preventScroll: true });
      requestAnimationFrame(() => start.style.removeProperty('visibility'));
      reveal();
    }
    if ((requested || !shot) && document.fullscreenElement === viewer) toggleFullscreen();
  }

  function setPlaying(control, running) {
    control.classList.toggle('playing', running);
    setLabel(control, running ? labels.pauseShow : labels.play);
  }
  function pause() {
    if (!playing) return;
    clearInterval(interval);
    if (exhibition) playback.textContent = labels.resume;
    else setPlaying(playing, false);
    playing = null;
    reveal();
  }
  function select(shot) {
    if (exhibition) {
      exhibition.shot = shot;
      shot.append(panel);
      playback.textContent = labels.pause;
      playing = playback;
    } else {
      if (playing) setPlaying(playing, false);
      playing = shot.querySelector('.play');
      setPlaying(playing, true);
    }
    playing.focus({ preventScroll: true });
  }
  function play() {
    leave();
    select(visible());
    reveal();
    interval = setInterval(advance, 7000);
  }
  function advance() {
    const shot = visible();
    if (!shot || document.hidden || shot !== playing.closest('.shot')) return pause();
    // Native fragment navigation also selects the right controls without
    // scroll timelines. Replace so Back won't replay the whole show.
    const next = shot.nextElementSibling || viewer.firstElementChild;
    crossfade(next);
    location.replace('#' + next.id);
    select(next);
  }

  async function toggleFullscreen() {
    try {
      if (document.fullscreenElement === viewer) await document.exitFullscreen();
      else {
        const show = exhibition;
        await viewer.requestFullscreen();
        // An exit can beat an asynchronous fullscreen request.
        if (show && !exhibition && document.fullscreenElement === viewer) await document.exitFullscreen();
      }
    } catch {
      // A browser or embedding policy can still refuse the request.
      for (const control of viewer.querySelectorAll('.fullscreen')) control.hidden = true;
    }
  }
  viewer.addEventListener('click', e => {
    if (e.target.closest('.exhibit')) {
      const requested = !!fullscreen && !document.fullscreenElement;
      exhibition = { requested };
      moveStrip(null);
      viewer.classList.add('exhibition');
      play();
      if (requested) toggleFullscreen();
    } else if (e.target === exit) endExhibition();
    else if (e.target.closest('.play')) {
      if (playing) pause();
      else play();
    } else if (e.target.closest('.fullscreen')) {
      toggleFullscreen();
    }
  });
  document.addEventListener('fullscreenchange', () => {
    const full = document.fullscreenElement === viewer;
    if (!full) endExhibition();
    if (!exhibition) pause();
    reveal();
    // Close navigates to a tile that is inert until fullscreen ends.
    if (!full) document.querySelector('.frame:target')?.focus();
    for (const control of viewer.querySelectorAll('.fullscreen')) {
      setLabel(control, full ? labels.exitFullscreen : labels.fullscreen);
    }
  });
  // On Back, restore the normal layout before other hash listeners read
  // geometry. Otherwise WebKit can reopen with both control rows hidden.
  window.addEventListener('hashchange', () => {
    if (exhibition && !exhibition.shot.matches(':target')) return endExhibition();
    if (playing && !playing.closest('.shot').matches(':target')) pause();
    if (document.fullscreenElement === viewer && !viewer.clientWidth) toggleFullscreen();
  }, true);
  window.addEventListener('pagehide', () => {
    endExhibition(true);
    pause();
  });
  document.addEventListener('visibilitychange', pause);
  document.addEventListener('keydown', e => {
    if (exhibition && e.key === 'Escape') {
      e.preventDefault();
      return endExhibition();
    }
    if (exhibition && !modified(e) && e.key === ' ' && e.target !== exit) {
      e.preventDefault();
      if (!e.repeat) playback.click();
      return;
    }
    if (e.target !== playing || !['Enter', ' '].includes(e.key)) pause();
  });
  viewer.addEventListener('wheel', pause, { passive: true });
  for (const event of ['pointerdown', 'click']) {
    viewer.addEventListener(event, e => {
      if (!e.target.closest('.play')) pause();
    }, true);
  }

  // Revalidate the named public gallery, including from home and /photo/.
  // Never derive a request from a saved key, filename or visitor query.
  const id = gallery.dataset.gallery;
  const lang = document.documentElement.lang;
  const path = '/' + id + (lang === 'en' ? '' : '?lang=' + encodeURIComponent(lang));
  const main = gallery.parentElement;
  const galleryLinks = new Map();
  for (const link of document.querySelectorAll('.site-header a, body > .languages a')) {
    if (link.pathname === '/' + id) galleryLinks.set(link, link.getAttribute('href'));
  }

  // The share URL identifies its own photo even after a swipe or Close.
  // Only use an ID still present in this published viewer.
  function sharedShot() {
    const prefix = '/photo/' + id + '.';
    if (!location.pathname.startsWith(prefix)) return;
    const shot = document.getElementById(location.pathname.slice(prefix.length));
    if (shot?.parentElement === viewer) return shot;
  }

  // Back or Forward may restore an earlier /photo/ URL in this same
  // document, even when the next conditional check has no new markup.
  function validateShare() {
    if (!location.pathname.startsWith('/photo/') || sharedShot()) return;
    const target = document.getElementById(location.hash.slice(1));
    history.replaceState(history.state, '', path + (main.contains(target) ? location.hash : ''));
  }
  window.addEventListener('popstate', validateShare);
  window.addEventListener('pageshow', validateShare);

  function refreshCard(preview) {
    // Reuse the server's selection and truncation rules for authored
    // text, positional descriptions and optional image alternatives.
    const fields = [
      ['image', preview.href],
      ['description', preview.dataset.cardDescription],
      ['image:alt', preview.dataset.cardAlt],
    ];
    for (const [attr, prefix] of [['property', 'og:'], ['name', 'twitter:']]) {
      for (const [field, value] of fields) {
        const key = prefix + field;
        let tag = document.head.querySelector('meta[' + attr + '="' + key + '"]');
        if (!value) {
          tag?.remove();
          continue;
        }
        if (!tag) {
          tag = document.createElement('meta');
          tag.setAttribute(attr, key);
          document.head.append(tag);
        }
        tag.content = value;
      }
    }
  }

  // After rebuilding a closed viewer, wait until Back actually returns
  // to the fragment-free share before restoring its autofocus snap point.
  window.addEventListener('hashchange', () => {
    if (location.hash) return;
    const shot = sharedShot();
    if (!shot) return;
    shot.autofocus = true;
    viewer.scrollLeft = Array.prototype.indexOf.call(viewer.children, shot) * viewer.clientWidth;
    shot.focus({ preventScroll: true });
  }, true);

  function scrollAnchor(find) {
    if (!scrollY) return;
    for (const frame of gallery.querySelectorAll('.frame')) {
      const { top, bottom } = frame.getBoundingClientRect();
      if (bottom > 0 && top < innerHeight && find(frame.hash)) return { hash: frame.hash, top };
    }
  }

  function refreshShot(current, fresh) {
    current.setAttribute('aria-label', fresh.getAttribute('aria-label'));
    current.querySelector('.shot-alias').id = fresh.querySelector('.shot-alias').id;
    current.querySelector('.close').href = fresh.querySelector('.close').getAttribute('href');
    if (current.querySelector('.photo-language[open]')) {
      fresh.querySelector('.photo-language')?.setAttribute('open', '');
    }
    current.querySelector('.controls').replaceWith(fresh.querySelector('.controls'));
    const picture = current.querySelector('picture');
    const replacement = fresh.querySelector('picture');
    const img = picture.querySelector('img');
    const incoming = replacement.querySelector('img');
    img.alt = incoming.alt;
    if (picture.isEqualNode(replacement)) return;
    // Layout and available encodings can change on the same photo.
    // Retire any earlier detail decode, retaining the zoom and pan.
    if (active?.shot === current && img.getAttribute('src') !== incoming.getAttribute('src')) {
      clearLoading(active);
      clearTimeout(active.timer);
      active.layer?.remove();
      active.original?.removeAttribute('src');
      active = { ...active, timer: null, layer: null, original: null };
    }
    // Keep a matching source throughout the swap. Removing every source
    // first can make Firefox start fetching the full-size fallback.
    const previous = picture.querySelectorAll('source');
    picture.prepend(...replacement.querySelectorAll('source'));
    for (const source of previous) source.remove();
    for (const attr of ['aria-hidden', 'data-zoom', 'style', 'src']) {
      if (incoming.getAttribute(attr) === img.getAttribute(attr)) continue;
      if (incoming.hasAttribute(attr)) img.setAttribute(attr, incoming.getAttribute(attr));
      else img.removeAttribute(attr);
    }
  }

  // The incoming document is inert. Only mount these three server-rendered
  // regions. In particular, never replace a form, run scripts or preload
  // pictures just to compare two versions of a gallery.
  function reconcile(next) {
    const intro = main.querySelector('.intro');
    const tiles = next?.querySelector('.gallery');
    const shots = Array.from(next?.querySelector('.viewer')?.children || []);
    const frames = Array.from(tiles?.querySelectorAll('.frame') || []);
    if (next && (!next.dataset.revision || !next.querySelector('.intro') ||
        tiles?.dataset.gallery !== id || !next.querySelector('.viewer') ||
        shots.length !== frames.length || shots.some((shot, i) =>
          !shot.matches('.shot') || frames[i].getAttribute('href') !== '#' + shot.id))) return false;
    const revision = next?.dataset.revision || '';
    if (revision === main.dataset.revision) {
      validateShare();
      return true;
    }

    const current = visible();
    const index = current ? shots.findIndex(shot => shot.id === current.id) : -1;
    const multi = shots.length > 1;
    const running = !!playing;
    const focused = document.activeElement;
    const viewerFocus = viewer.contains(focused);
    const byHash = new Map(frames.map(frame => [frame.getAttribute('href'), frame]));
    const find = hash => byHash.get(hash);
    const anchor = scrollAnchor(find);
    const oldTile = focused.closest('.frame, .resume');
    const oldIndex = Array.prototype.indexOf.call(viewer.children, current);
    const target = document.querySelector('.frame:target');
    const wasOpen = overview.open;
    const resume = gallery.querySelector('.resume');
    const nearest = i => frames[Math.min(i, frames.length - 1)] || main;

    clearFade();
    clearPreview();
    clearCopied();
    closeGrid(false);
    moveStrip(null);
    if (index < 0) leave();
    if (!multi || (index < 0 && !running)) {
      endExhibition(true);
      pause();
      if (document.fullscreenElement === viewer) toggleFullscreen();
    }
    if (next) {
      intro.replaceWith(next.querySelector('.intro'));
      gallery.setAttribute('aria-label', tiles.getAttribute('aria-label'));
      for (const [link, href] of galleryLinks) {
        link.setAttribute('href', href);
        link.removeAttribute('aria-disabled');
      }
    } else {
      // A hidden or unpublished gallery returns 404. Keep checking the
      // same named route so republishing can restore it.
      const empty = document.createElement('p');
      empty.textContent = labels.empty;
      intro.replaceChildren(intro.querySelector('h1'), empty);
      for (const link of galleryLinks.keys()) {
        link.removeAttribute('href');
        link.setAttribute('aria-disabled', 'true');
      }
    }
    gallery.replaceChildren(...(resume ? [resume] : []), ...Array.from(tiles?.children || []));

    // Keep the visible snap point mounted. Updating its controls also
    // withdraws stale links and gives Close the new tile number.
    for (const shot of Array.from(viewer.children)) {
      if (shot !== current || index < 0) shot.remove();
    }
    if (index >= 0) {
      refreshShot(current, shots[index]);
      for (const shot of shots.slice(0, index)) viewer.insertBefore(shot, current);
      for (const shot of shots.slice(index + 1)) viewer.append(shot);
      viewer.scrollLeft = index * viewer.clientWidth;
    } else {
      for (const shot of shots) viewer.append(shot);
    }
    for (const shot of viewer.children) enhance(shot);

    // A share page has its own canonical and preview even when the
    // visitor has already navigated to a different photo in the viewer.
    const shared = sharedShot();
    const preview = shared && find('#' + shared.id).closest('figure').querySelector('link[itemprop="contentUrl"]');
    if (preview) {
      // The tile and the social card use the same public image URL.
      // A rename changes that URL without changing the share identity.
      refreshCard(preview);
    } else {
      if (location.pathname.startsWith('/photo/')) history.replaceState(history.state, '', path + location.hash);
      const metadata = 'link[rel="canonical"], meta[property^="og:"], meta[name^="twitter:"]';
      for (const tag of document.head.querySelectorAll(metadata)) tag.remove();
      if (next) document.head.append(...next.getRootNode().querySelectorAll(metadata));
    }
    for (const hint of document.head.querySelectorAll('link[rel="preload"][as="image"]')) hint.remove();
    if (current && index < 0) {
      const destination = nearest(oldIndex);
      location.replace(running && multi ? destination.hash : '#' + destination.id);
      if (running && multi) select(document.getElementById(destination.hash.slice(1)));
    } else if (index >= 0) {
      if (!current.matches(':target') && (location.hash || !current.autofocus)) {
        // Normalizing an alias or a swiped slide changes :target. Its
        // queued event must not dismiss the overview we are restoring.
        const hash = '#' + current.id;
        if (multi && wasOpen) overviewRetarget = { from: location.href, to: new URL(hash, location.href).href };
        location.replace(hash);
      }
      if (multi && running) select(current);
      followStrip();
      previewVisible();
      if (multi && wasOpen) openGrid();
    } else if (target) {
      const frame = find(target.hash);
      history.replaceState(history.state, '', location.pathname + location.search + (frame ? '#' + frame.id : ''));
    }

    document.dispatchEvent(new Event('gallerychange'));
    // Reused controls can be connected again but lose focus on detach.
    if (document.activeElement !== focused && (!current || index >= 0)) {
      let restore;
      if (oldTile) restore = find(oldTile.hash) || nearest(Number(oldTile.id.slice(5)) - 1);
      else if (current && viewerFocus) {
        if (focused === back && overview.open) restore = back;
        else if (wasOpen && overview.open) {
          restore = Array.from(grid.children).find(link => link.hash === focused.hash) ||
            grid.querySelector('[aria-current]');
          revealGridLink(restore);
        } else if (focused.dataset.thumbnailLabel) {
          restore = Array.from(nearby.children).find(link => link.hash === focused.hash);
        } else if (focused.matches('summary')) {
          restore = current.querySelector('.photo-language summary');
        } else if (focused.hreflang) {
          restore = Array.from(current.querySelectorAll('.photo-language a'))
            .find(link => link.hreflang === focused.hreflang);
        } else if (focused.classList.length) {
          restore = current.querySelector('.' + CSS.escape(focused.classList[0]));
        }
        restore ||= current;
      }
      restore?.focus({ preventScroll: true });
    }
    const frame = anchor && find(anchor.hash);
    if (frame && (!current || index >= 0)) window.scrollBy(0, frame.getBoundingClientRect().top - anchor.top);
    main.dataset.revision = revision;
    return true;
  }

  const period = 30000;
  let timer, request, tag, retry = period;
  function available() {
    return !document.hidden && !document.prerendering && navigator.onLine !== false;
  }
  function schedule(delay) {
    clearTimeout(timer);
    if (available()) timer = setTimeout(check, delay);
    else request?.abort();
  }
  async function check() {
    if (!available() || request) return;
    const controller = new AbortController();
    request = controller;
    const timeout = setTimeout(() => controller.abort(), 15000);
    try {
      const response = await fetch(path, {
        mode: 'same-origin', redirect: 'error', signal: controller.signal,
        cache: tag ? 'no-store' : 'no-cache',
        headers: tag ? { 'If-None-Match': tag } : {},
      });
      if (response.status === 304) {
        validateShare();
        retry = period;
        return;
      }
      const missing = response.status === 404;
      if (!missing && (response.status !== 200 || !response.headers.get('content-type')?.startsWith('text/html'))) {
        retry = Math.min(retry * 2, 300000);
        return;
      }
      const body = await response.text();
      if (controller.signal.aborted || !available()) return;
      const template = document.createElement('template');
      if (!missing) template.innerHTML = body;
      const next = template.content.querySelector('main[data-revision]');
      if (!missing && (!next || !template.content.querySelector('footer.site-footer'))) return;
      if (!reconcile(next)) return;
      tag = missing ? null : response.headers.get('etag');
      retry = missing ? Math.min(retry * 2, 300000) : period;
    } catch {
      // Leave the last complete publication in place until we reconnect.
      retry = Math.min(retry * 2, 300000);
    } finally {
      clearTimeout(timeout);
      request = null;
      schedule(retry);
    }
  }
  window.addEventListener('pagehide', () => {
    clearTimeout(timer);
    request?.abort();
  });
  window.addEventListener('pageshow', event => schedule(event.persisted ? 0 : period));
  window.addEventListener('online', () => schedule(0));
  window.addEventListener('offline', () => schedule(period));
  document.addEventListener('visibilitychange', () => schedule(0));
})();
