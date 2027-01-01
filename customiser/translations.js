'use strict';

// A private content file can include contact details and unpublished paths.
// Keep one draft outside appearance, site settings and saved profiles.
const contentEditor = (() => {
  const dialog = byId('translations');
  const panel = byId('translationDraft');
  const status = byId('contentStatus');
  const language = byId('translationLanguage');
  const section = byId('translationSection');
  const targets = byId('translationTargets');
  const fields = byId('translationFields');
  const saved = byId('savedContent');
  const limit = 1024 * 1024;
  const siteText = { name: 'Site name', slogan: 'Slogan' };
  const aboutText = { bio: 'Biography', location: 'Location' };
  const galleryText = { title: 'Gallery title', tagline: 'Tagline',
    introduction: 'Folder introduction', description: 'Search and link description' };
  const photoText = { caption: 'Photo title', description: 'Photo description', alt: 'Alt text' };
  let content;
  let dirty = false;
  let importWarning = '';
  let attempt = 0;

  // Mirror the supported content.rs fields, rejecting unknown data instead
  // of silently stripping it or copying arbitrary settings to the download.
  function readContent(bytes) {
    const text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes);
    const data = JSON.parse(text);
    let keys = 0;
    function check(ok) {
      if (!ok) throw new Error();
    }
    function object(value, validate) {
      check(value && typeof value === 'object' && !Array.isArray(value));
      for (const [key, item] of Object.entries(value)) {
        keys++;
        validate(key, item);
      }
    }
    function record(value, strings, other = {}, required = []) {
      object(value, (key, item) => {
        if (Object.hasOwn(strings, key)) check(validText(item));
        else {
          check(Object.hasOwn(other, key));
          other[key](item);
        }
      });
      for (const key of required) check(Object.hasOwn(value, key));
    }
    function list(value, validate) {
      check(Array.isArray(value));
      value.forEach(validate);
    }
    const flag = value => check(typeof value === 'boolean');
    const dimension = n => check(n > 0 && Number.isFinite(n) && n <= Number.MAX_SAFE_INTEGER);
    const ids = new Map();
    record(data, siteText, {
      markPlaceholders: flag, autoScanFolders: flag,
      about: value => record(value, { ...aboutText, photo: true }, {}, ['photo', 'bio']),
      contact: value => record(value, { endpoint: true, email: true }),
      socials: value => list(value, item => {
        record(item, { type: true, url: true }, {}, ['type', 'url']);
        check(item.type.length);
      }),
      categories: value => {
        check(value?.length);
        list(value, gallery => {
          record(gallery, { id: true, title: true, layout: true, tagline: true, description: true }, {
            photos: photos => list(photos, photo => record(photo, { src: true, ...photoText }, {
              w: dimension, h: dimension, placeholder: flag, full: flag, isolate: flag, feature: flag,
            }, ['src', 'w', 'h'])),
          }, ['id', 'title', 'layout', 'photos']);
          check(galleryId(gallery.id));
          const previous = ids.get(gallery.id);
          check(!previous || JSON.stringify(previous) === JSON.stringify(gallery));
          ids.set(gallery.id, gallery);
        });
      },
      translations: value => object(value, (code, site) => {
        check(['fr', 'es', 'de', 'it'].includes(code));
        record(site, siteText, {
          about: about => record(about, aboutText),
          galleries: galleries => object(galleries, (id, gallery) => {
            check(galleryId(id));
            record(gallery, galleryText, {
              photos: photos => object(photos, (name, photo) => {
                check(photoName(name));
                record(photo, photoText);
              }),
            });
          }),
        });
      }),
    });
    // Count every original member, including escaped duplicate keys.
    check(text.replace(/"(?:[^"\\]|\\.)*"/gu, '').split(':').length === keys + 1);
    return data;
  }

  // Gallery IDs can be JavaScript property names, including "__proto__".
  const own = (object, key) => object && Object.hasOwn(object, key) ? object[key] : undefined;
  function setText(path, value) {
    if (!value && path.reduce(own, content) === undefined) return;
    const parents = [];
    let node = content;
    for (const key of path.slice(0, -1)) {
      if (!Object.hasOwn(node, key)) {
        Object.defineProperty(node, key, { value: {}, configurable: true, enumerable: true });
      }
      parents.push([node, key]);
      node = node[key];
    }
    if (value) node[path.at(-1)] = value;
    else {
      delete node[path.at(-1)];
      for (const [parent, key] of parents.reverse()) {
        if (Object.keys(parent[key]).length) break;
        delete parent[key];
      }
    }
    dirty = true;
    saved.hidden = true;
    message('Changes in this tab only. Download content.json before leaving this site.');
  }

  function message(text, error = false) {
    if (status.textContent !== text) status.textContent = text;
    status.classList.toggle('error', error);
  }

  function element(tag, text) {
    const node = document.createElement(tag);
    node.textContent = text;
    return node;
  }

  function rows(labels, base, path = []) {
    const code = language.value;
    const locale = language.selectedOptions[0].text;
    for (const [key, label] of Object.entries(labels)) {
      const route = ['translations', code, ...path, key];
      const row = document.createElement('fieldset');
      const grid = document.createElement('div');
      grid.className = 'captionGrid';
      const english = element('div', 'English base');
      const sample = element('p', base[key] === undefined ? 'Check site settings' : base[key] || 'Blank');
      sample.className = 'textPreview';
      sample.id = 'base-' + key;
      english.append(sample);
      const edit = document.createElement('div');
      const input = document.createElement('textarea');
      input.autocomplete = 'off';
      input.spellcheck = false;
      input.rows = 2;
      input.lang = code;
      input.id = 'translate-' + key;
      input.setAttribute('aria-label', locale + ' · ' + label);
      input.value = route.reduce(own, content) ?? '';
      const state = element('label', '');
      state.htmlFor = input.id;
      state.id = 'fallback-' + key;
      input.setAttribute('aria-describedby', state.id + ' ' + sample.id);
      const clear = element('button', 'Use English');
      clear.setAttribute('aria-label', 'Use English for ' + label);
      const update = () => {
        const blank = !/\P{White_Space}/u.test(input.value);
        state.textContent = locale + (blank ? ' · English fallback' : ' · Translated');
        clear.disabled = route.reduce(own, content) === undefined;
      };
      input.oninput = () => {
        if (!validText(input.value)) {
          input.value = route.reduce(own, content) ?? '';
          message('Edit rejected. Remove tabs and control characters.', true);
        } else {
          setText(route, /\P{White_Space}/u.test(input.value) ? input.value : '');
        }
        update();
      };
      clear.onclick = () => {
        input.value = '';
        input.oninput();
        input.focus();
      };
      update();
      edit.append(state, input, clear);
      grid.append(english, edit);
      row.append(element('legend', label), grid);
      fields.append(row);
    }
  }

  // Match image_path and local_path. Check the entire source first, then
  // normalize dot segments and decode each path component exactly once.
  function filename(photo) {
    if (photo.placeholder || /[\\:\p{Cc}]/u.test(photo.src)) return;
    try {
      const url = new URL('https://local.invalid/' + photo.src.replace(/^\/+/, ''));
      const [route, ...parts] = url.pathname.slice(1).split('/').map(decodeURIComponent);
      if (route !== 'images' || parts.some(part => part.startsWith('.') || /[/\\\0]/.test(part))) return;
      if (photoName(parts.at(-1))) return parts.at(-1);
    } catch { /* Unusable local URL. Preserve the original entry. */ }
  }

  function picker(label, values, selected, valid, change) {
    const wrapper = document.createElement('div');
    const select = document.createElement('select');
    select.autocomplete = 'off';
    select.id = 'translation' + label;
    const caption = element('label', label);
    caption.htmlFor = select.id;
    for (const value of values) {
      const folder = label === 'Gallery' && previews.get(value)?.folder;
      select.add(new Option(folder && folder !== value ? folder + ' · ' + value : value, value));
    }
    if (selected && values.has(selected)) select.value = selected;
    select.disabled = !values.size;
    select.onchange = () => change(select.value);
    const more = document.createElement('details');
    const input = document.createElement('input');
    input.type = 'text';
    input.autocomplete = 'off';
    input.spellcheck = false;
    const hint = label === 'Gallery' ? 'Exact gallery ID' : 'Exact filename with extension';
    const manual = element('label', hint);
    const add = element('button', 'Select');
    add.onclick = () => {
      if (!valid(input.value)) {
        input.setCustomValidity('Check the ' + hint.toLowerCase() + '.');
        input.reportValidity();
        return;
      }
      if (!values.has(input.value)) select.add(new Option(input.value, input.value));
      values.add(input.value);
      select.value = input.value;
      select.disabled = false;
      input.value = '';
      more.open = false;
      select.onchange();
      select.focus();
    };
    input.oninput = () => input.setCustomValidity('');
    input.onkeydown = event => { if (event.key === 'Enter') add.click(); };
    manual.append(input);
    more.append(element('summary', 'Enter another ' + label.toLowerCase()), manual, add);
    wrapper.append(caption, select, more);
    targets.append(wrapper);
    return select;
  }

  function showTargets() {
    const previous = byId('translationGallery')?.value;
    fields.replaceChildren();
    targets.replaceChildren();
    if (section.value === 'site') {
      const site = siteDraft();
      rows(siteText, { name: content.name ?? (site.name || undefined),
        slogan: content.slogan ?? (site.slogan || undefined) });
      rows(aboutText, content.about ?? {}, ['about']);
      return;
    }
    const categories = content.categories ?? [];
    const variants = () => Object.values(content.translations ?? {});
    const ids = new Set([...categories.map(item => item.id), ...entries.map(entry => entry.id),
      ...variants().flatMap(site => Object.keys(site.galleries ?? {})), ...layouts]);
    if (previous) ids.add(previous);
    const gallery = picker('Gallery', ids, previous ?? activeGallery?.id, galleryId, showGallery);
    showGallery(gallery.value);

    function showGallery(id) {
      gallery.parentElement.nextElementSibling?.remove();
      const category = categories.find(item => item.id === id);
      const path = ['galleries', id];
      if (section.value === 'gallery') {
        fields.replaceChildren(element('p', 'Introductions only appear with a published description.txt and no English gallery description.'));
        rows(galleryText, category ?? { title: layouts.includes(id) ? title(id) : undefined }, path);
        return;
      }
      const local = entries.find(item => item.id === id);
      const photos = category?.photos ?? [];
      const names = new Set([...photos.map(filename), ...(previews.get(id)?.photos ?? []).map(p => p.name),
        local?.cover, ...(local?.photoOrder ?? []), ...Object.keys(local?.focalPoints ?? {}),
        ...(settings.photoText ?? []).filter(item => item.gallery === id).map(item => item.file),
        ...variants().flatMap(site => Object.keys(own(site.galleries, id)?.photos ?? {}))].filter(photoName));
      const file = picker('Filename', names, '', photoName, showPhoto);
      showPhoto(file.value);

      function showPhoto(name) {
        fields.replaceChildren(element('p', 'Only unique published filenames receive translations. Without explicit alt text, Darkroom can use the translated description or title.'));
        if (!name) return;
        const matches = photos.filter(photo => filename(photo) === name);
        if (matches.length > 1) fields.append(element('p', 'Multiple imported photos have this filename.'));
        rows(photoText, { ...(matches.length === 1 ? matches[0] : {}), ...savedText(name, { id }) },
          [...path, 'photos', name]);
      }
    }
  }

  section.onchange = showTargets;
  language.onchange = () => {
    const selected = byId('translationFilename') ?? byId('translationGallery');
    if (selected) selected.onchange();
    else showTargets();
  };

  function warning() {
    return content ? '\n\nThis discards the separate content.json draft. Download it first to keep your work.' : '';
  }

  function reset(next) {
    ++attempt;
    content = next;
    dirty = false;
    importWarning = '';
    saved.hidden = true;
    panel.inert = false;
    panel.hidden = byId('contentReminder').hidden = !content;
    language.selectedIndex = section.selectedIndex = 0;
    targets.replaceChildren();
    fields.replaceChildren();
    message('');
    if (content) showTargets();
  }

  function cancelRead() {
    if (!panel.inert) return;
    ++attempt;
    panel.inert = false;
    importWarning = 'Opening content.json was cancelled.' +
      (content ? ' Downloading will use the earlier draft.' : '');
    message(importWarning, true);
  }

  byId('openTranslations').onclick = () => {
    // A rapid reopen can precede the queued close event.
    cancelRead();
    if (content) showTargets();
    dialog.showModal();
    byId('translationTitle').focus();
    dialog.scrollTop = 0;
  };
  byId('closeTranslations').onclick = () => dialog.close();
  dialog.onclose = () => {
    if (dialog.open) return;
    cancelRead();
    targets.replaceChildren();
    fields.replaceChildren();
  };
  byId('newContent').onclick = () => {
    if (content && !confirm('Start a new content file?' + warning())) return;
    reset({});
    message('New file. Installing it replaces any existing content.json.');
  };
  byId('importContent').onclick = () => byId('contentFile').click();
  byId('contentFile').onchange = async event => {
    const file = event.target.files[0];
    event.target.value = '';
    if (!file) return;
    const token = ++attempt;
    panel.inert = true;
    saved.hidden = true;
    message('Opening content.json…');
    try {
      if (file.size > limit) throw new Error();
      const bytes = await file.arrayBuffer();
      if (token !== attempt || !dialog.open) return;
      const next = readContent(bytes);
      if (content && !confirm('Open this file?' + warning())) return cancelRead();
      reset(next);
      message('Opened content.json. Other supported settings will be kept.');
    } catch {
      if (token !== attempt || !dialog.open) return;
      panel.inert = false;
      importWarning = 'The last file could not be opened. This download uses the earlier draft.';
      message('Could not open content.json. Use UTF-8 JSON up to 1 MiB with supported fields and unique keys. Your draft is unchanged.', true);
    }
  };

  byId('downloadContent').onclick = () => {
    if (!content || panel.inert) return;
    let file = new Blob([JSON.stringify(content, null, 2) + '\n'], { type: 'application/json' });
    if (file.size > limit) file = new Blob([JSON.stringify(content)], { type: 'application/json' });
    if (file.size > limit) {
      message('Over 1 MiB. Shorten the translations before downloading.', true);
      return;
    }
    if (!confirm((importWarning ? importWarning + '\n\n' : '') +
        'Installing this file replaces all of content.json. Did you open the current file first, or is this a new site?')) return;
    downloadFile(file, 'content.json');
    saved.hidden = !dirty;
    message('Check the download before closing Studio. Keep content.json private.');
  };
  saved.onclick = () => {
    dirty = false;
    saved.hidden = true;
    message('Download confirmed.');
    byId('downloadContent').focus();
  };
  window.addEventListener('beforeunload', event => {
    if (!dirty) return;
    event.preventDefault();
    event.returnValue = true;
  });
  return { reset, warning };
})();
