'use strict';

// Match photos/downloads.rs. Keep omissions, order and explicit off choices
// intact, even for galleries and photos absent from the local preview.
const downloadsEditor = (() => {
  const limit = 64 * 1024;
  const modes = ['off', 'web', 'original'];
  const dialog = byId('downloads');
  const panel = byId('downloadsDraft');
  const status = byId('downloadsStatus');
  const saved = byId('savedDownloads');
  const protection = byId('downloadsProtection');
  const mark = byId('downloadsMark');
  const galleryPicker = byId('downloadsGalleryPicker');
  const photoPicker = byId('downloadsPhotoPicker');
  const fallback = byId('downloadsDefault');
  const mode = byId('downloadsMode');
  const withdraw = byId('clearDownloadGallery');
  let rules, gallery, photo;
  let attempt = 0;
  let dirty = false;
  let importWarning = '';

  function readRules(bytes) {
    const text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes);
    const data = JSON.parse(text);
    const fields = validateRules(data);
    if (text.replace(/"(?:[^"\\]|\\.)*"/gu, '').split(':').length !== fields + 1) throw new Error();
    return data;
  }

  function validateRules(data) {
    const ids = new Set();
    let fields = 0;
    if (!Array.isArray(data)) throw new Error();
    for (const rule of data) {
      const keys = ['gallery'];
      if (Object.hasOwn(rule, 'default')) keys.push('default');
      if (Object.hasOwn(rule, 'photos')) keys.push('photos');
      requireFields(rule, keys);
      fields += keys.length;
      if (!galleryId(rule.gallery) || ids.has(rule.gallery) ||
          ('default' in rule && !modes.includes(rule.default)) ||
          ('photos' in rule && !Array.isArray(rule.photos))) throw new Error();
      ids.add(rule.gallery);
      const names = new Set();
      for (const item of rule.photos ?? []) {
        requireFields(item, ['file', 'mode']);
        fields += 2;
        if (!photoName(item.file) || names.has(item.file) || !modes.includes(item.mode)) throw new Error();
        names.add(item.file);
      }
    }
    if (new Blob([JSON.stringify(data)]).size > limit) throw new Error();
    return fields;
  }

  function fileFor(data) {
    const blob = text => new Blob([text], { type: 'application/json' });
    const pretty = blob(JSON.stringify(data, null, 2) + '\n');
    return pretty.size <= limit ? pretty : blob(JSON.stringify(data));
  }

  function message(text, error = false) {
    status.textContent = text;
    status.classList.toggle('error', error);
  }

  function current() {
    return rules.find(rule => rule.gallery === gallery.value);
  }

  // Never rewrite an original choice based on a preview. A server override
  // can expose the upload even if the current appearance file protects it.
  function showPolicy() {
    const policy = protection.value === 'inherit' ? String(settings.protectOriginals ?? false) : protection.value;
    const missing = policy === 'true' && !mark.checked;
    const marked = policy !== 'unmarked' && mark.checked;
    byId('downloadsPolicy').textContent = missing
      ? 'Marked protection requires watermark.png. Without it Darkroom cannot start.'
      : policy === 'unmarked' ? 'Originals protected. Unmarked web copies only, even with a watermark installed.'
      : policy === 'true' ? 'Originals protected. Watermarked web copies only.'
      : marked ? 'Watermarked web links only. Direct original URLs remain public.'
      : 'Originals are public. Off hides download links only.';
    const effective = (choice, filename = '') => {
      if (choice === 'off' || missing) return 'off';
      const web = choice === 'web' || marked || policy === 'unmarked';
      // GIFs are accepted in download rules but excluded by the WebP encoder.
      if (web && /\.gif$/i.test(filename)) return 'unavailable (no web copy for GIFs)';
      const conditions = [];
      if (filename && mode.value) conditions.push('the published filename is unique');
      if (web) conditions.push('a distinct verified WebP is available');
      const link = marked ? 'watermarked web' : web ? 'web' : 'original';
      return link + (conditions.length ? ' if ' + conditions.join(' and ') : '');
    };
    const selected = mode.value || fallback.value;
    const file = photo.value ? ' · ' + JSON.stringify(photo.value) + ' → ' + effective(selected, photo.value) : '';
    byId('downloadsEffective').textContent = gallery.value + ' default → ' + effective(fallback.value) + file;
  }
  protection.onchange = mark.onchange = showPolicy;

  function showChoices() {
    const rule = current();
    const option = gallery.selectedOptions[0];
    option.dataset.name ??= option.text;
    const label = option.dataset.name + summary(rule);
    if (option.text !== label) option.text = label;
    const choices = new Map(rule?.photos?.map(item => [item.file, item.mode]));
    fallback.value = rule?.default ?? 'off';
    mode.value = choices.get(photo.value) ?? '';
    mode.disabled = !photo.value;
    withdraw.disabled = !rule;
    for (const option of photo.options) {
      const choice = choices.get(option.value);
      const label = option.value + (choice ? ' · ' + choice : '');
      if (option.textContent !== label) option.text = label;
    }
    showPolicy();
  }

  function showGallery() {
    photoPicker.replaceChildren();
    const files = new Set([...(current()?.photos ?? []).map(item => item.file),
      ...contentEditor.photoNames(gallery.value)]);
    photo = targetPicker(photoPicker, 'downloads', 'Filename', files, '', photoName, showChoices);
    showChoices();
  }

  function summary(rule) {
    const count = rule?.photos?.length ?? 0;
    return ' · ' + (rule?.default ?? 'off') + ' · ' + count + (count === 1 ? ' override' : ' overrides');
  }

  function showTargets() {
    galleryPicker.replaceChildren();
    const ids = new Set([...rules.map(rule => rule.gallery), ...contentEditor.galleryIds()]);
    gallery = targetPicker(galleryPicker, 'downloads', 'Gallery', ids,
      rules[0]?.gallery ?? activeGallery?.id, galleryId, showGallery);
    const byGallery = new Map(rules.map(rule => [rule.gallery, rule]));
    for (const option of gallery.options) {
      option.dataset.name = option.text;
      option.text += summary(byGallery.get(option.value));
    }
    showGallery();
  }

  function change(edit) {
    const next = structuredClone(rules);
    const index = next.findIndex(rule => rule.gallery === gallery.value);
    if (index < 0) next.push({ gallery: gallery.value });
    edit(next, index < 0 ? next.length - 1 : index);
    if (fileFor(next).size > limit) {
      message('Edit refused. Keep downloads.json within 64 KiB. Your choices are unchanged.', true);
      status.scrollIntoView({ block: 'nearest' });
    } else {
      rules = next;
      dirty = true;
      saved.hidden = true;
      message('Changes in this tab only. Download downloads.json before leaving this site.');
    }
    showChoices();
  }

  fallback.onchange = () => change((next, index) => {
    next[index].default = fallback.value;
  });
  mode.onchange = () => change((next, index) => {
    const choices = next[index].photos ??= [];
    const item = choices.find(entry => entry.file === photo.value);
    if (!mode.value && item) choices.splice(choices.indexOf(item), 1);
    else if (item) item.mode = mode.value;
    else if (mode.value) choices.push({ file: photo.value, mode: mode.value });
  });
  withdraw.onclick = () => {
    if (!confirm('Turn off all links for ' + gallery.value + ' and remove its photo overrides?')) return;
    change((next, index) => next.splice(index, 1));
    fallback.focus();
  };

  function warning() {
    return rules ? '\n\nThis discards the separate downloads.json draft. Download it first to keep your work.' : '';
  }

  function reset(next) {
    ++attempt;
    rules = next;
    dirty = false;
    importWarning = '';
    saved.hidden = true;
    panel.inert = false;
    panel.hidden = byId('downloadsReminder').hidden = !rules;
    galleryPicker.replaceChildren();
    photoPicker.replaceChildren();
    gallery = photo = undefined;
    byId('downloadsEffective').textContent = byId('downloadsPolicy').textContent = '';
    if (!rules) {
      protection.value = 'inherit';
      mark.checked = false;
      fallback.value = 'off';
      mode.value = '';
    } else showTargets();
    message('');
  }

  function cancelRead() {
    if (!panel.inert) return;
    ++attempt;
    panel.inert = false;
    importWarning = 'Opening downloads.json was cancelled.' + (rules ? ' Downloading will use the earlier draft.' : '');
    message(importWarning, true);
  }

  byId('openDownloads').onclick = () => {
    cancelRead();
    if (rules) showTargets();
    dialog.showModal();
    byId('downloadsTitle').focus();
    dialog.scrollTop = 0;
  };
  byId('closeDownloads').onclick = () => dialog.close();
  dialog.onclose = () => {
    if (!dialog.open) cancelRead();
  };
  byId('newDownloads').onclick = () => {
    if (rules && !confirm('Start with all download links off?' + warning())) return cancelRead();
    reset([]);
    message('New file. Installing it replaces all existing download choices.');
  };
  byId('importDownloads').onclick = () => byId('downloadsFile').click();
  byId('downloadsFile').onchange = async event => {
    const file = event.target.files[0];
    event.target.value = '';
    if (!file) return;
    const token = ++attempt;
    panel.inert = true;
    saved.hidden = true;
    message('Opening downloads.json…');
    try {
      if (file.size > limit) throw new Error();
      const bytes = await file.arrayBuffer();
      if (token !== attempt || !dialog.open) return;
      const next = readRules(bytes);
      if (rules && !confirm('Open this file?' + warning())) return cancelRead();
      reset(next);
      message('Opened downloads.json. Review all choices before installing.');
    } catch {
      if (token !== attempt || !dialog.open) return;
      panel.inert = false;
      importWarning = 'The last file could not be opened. This download uses the earlier draft.';
      message('Could not open downloads.json. Check UTF-8 JSON, the 64 KiB limit, unique fields, gallery IDs, filenames and modes. Your draft is unchanged.', true);
    }
  };

  byId('downloadRules').onclick = () => {
    if (!rules || panel.inert) return;
    const originals = rules.some(rule => rule.default === 'original' ||
      rule.photos?.some(item => item.mode === 'original'));
    const warning = originals ? 'Original selections can expose GPS and other metadata. Check PROTECT_ORIGINALS on the server before installing.\n\n' : '';
    if (!confirm((importWarning ? importWarning + '\n\n' : '') + warning +
        'Installing this file replaces all download choices. Have you checked the current site and file?')) return;
    downloadFile(fileFor(rules), 'downloads.json');
    saved.hidden = !dirty;
    message('Check the download before closing Studio. Keep downloads.json private.');
  };
  saved.onclick = () => {
    dirty = false;
    saved.hidden = true;
    message('Download confirmed.');
    byId('downloadRules').focus();
  };
  window.addEventListener('beforeunload', event => {
    if (!dirty || savedFile('downloads', rules)) return;
    event.preventDefault();
    event.returnValue = true;
  });
  return { reset, warning, validateRules,
    get draft() { return rules ?? null; },
    get uncertain() { return panel.inert || Boolean(importWarning); } };
})();
