'use strict';

const captionEditor = byId('captionEditor');
const captionPhoto = byId('captionPhoto');
const captionError = byId('captionError');
const missingText = byId('missingText');

function savedText(name, gallery = activeGallery) {
  return settings.photoText?.find(entry => entry.gallery === gallery.id && entry.file === name);
}

function textValue(key, value) {
  if (value === undefined) return 'Use site text';
  return value.trim() || (key === 'alt' ? 'Use fallback' : 'Clear');
}

function describeText(container, text) {
  container.replaceChildren();
  for (const [key, label] of Object.entries(textLabels)) {
    const line = document.createElement('p');
    line.textContent = label + ' · ' + textValue(key, text[key]);
    container.append(line);
  }
}

function reviewPhotoText() {
  const review = byId('reviewText');
  const entries = settings.photoText ?? [];
  review.hidden = !entries.length;
  review.querySelector('summary').textContent = 'Review public photo text · ' + entries.length;
  review.querySelector('ol').replaceChildren(...entries.map(entry => {
    const item = document.createElement('li');
    describeText(item, entry);
    item.prepend(entry.gallery + ' / ' + entry.file);
    return item;
  }));
}

function showMissingText(listed) {
  const others = (settings.photoText ?? []).filter(entry =>
    entry.gallery === activeGallery.id && !listed.has(entry.file));
  missingText.hidden = !others.length;
  missingText.querySelector('.actions').replaceChildren(
    ...others.map(({ file }, index) => textButton({ name: file }, missingText, index)));
}

// Build a replacement list without touching any saved object. Keep the original
// order of existing entries, including other galleries with the same filenames.
function prepareText(drafts, error) {
  const edits = (settings.photoText ?? []).slice();
  const bytes = data => new Blob([JSON.stringify(data)]).size;
  const limit = Math.max(maxBytes, bytes(settings));
  const tooLarge = 'These settings exceed 16 KiB. Shorten the text or select fewer photos.';
  let added = 0;
  for (const draft of drafts) {
    if (!Object.values(draft).every(validText)) {
      error.textContent = 'Remove control characters such as tabs before applying.';
      return;
    }
    const saved = savedText(draft.file);
    const hasText = Object.keys(textLabels).some(key => Object.hasOwn(draft, key));
    // Bound repeated text before serialising the full selection.
    if (hasText && (added += bytes(draft)) > limit) {
      error.textContent = tooLarge;
      return;
    }
    if (saved) edits.splice(edits.indexOf(saved), 1, ...(hasText ? [draft] : []));
    else if (hasText) edits.push(draft);
  }
  if (bytes({ ...settings, photoText: edits.length ? edits : undefined }) > limit) {
    error.textContent = tooLarge;
    return;
  }
  return edits;
}

function applyPhotoText(dialog, edits) {
  if (edits.length) settings.photoText = edits;
  else delete settings.photoText;
  dialog.close();
  showImages();
  save();
}

function textButton({ name, file }, list, index) {
  const button = document.createElement('button');
  const saved = savedText(name);
  button.className = saved ? 'editText saved' : 'editText';
  button.textContent = list === covers ? (saved ? 'Edit text · Saved' : 'Edit text') : name;
  button.setAttribute('aria-label', 'Edit text for ' + name + (saved ? ' · Saved' : ''));
  button.setAttribute('aria-haspopup', 'dialog');
  button.onclick = () => {
    const gallery = activeGallery.id;
    byId('captionTitle').textContent = gallery + ' / ' + name;
    captionError.textContent = '';
    captionPhoto.hidden = !file;
    if (file) captionPhoto.src = URL.createObjectURL(file);
    const fields = byId('captionFields');
    fields.replaceChildren();
    const draft = { ...saved, gallery, file: name };
    const preview = () => describeText(byId('captionPreview'), draft);
    for (const [key, label] of Object.entries(textLabels)) {
      const toggle = document.createElement('input');
      toggle.type = 'checkbox';
      toggle.autocomplete = 'off';
      toggle.checked = Object.hasOwn(draft, key);
      const row = document.createElement('label');
      row.append(toggle, label);
      const input = document.createElement('textarea');
      input.rows = key === 'description' ? 3 : 2;
      input.autocomplete = 'off';
      input.spellcheck = false;
      input.setAttribute('aria-label', label);
      input.value = draft[key] ?? '';
      const placeholder = () => {
        input.placeholder = toggle.checked ? 'Clear on site' : 'Use site text';
      };
      placeholder();
      const update = () => {
        if (toggle.checked) draft[key] = input.value;
        else {
          delete draft[key];
          input.value = '';
        }
        placeholder();
        preview();
      };
      toggle.onchange = update;
      input.oninput = () => {
        toggle.checked = true;
        update();
      };
      fields.append(row, input);
    }
    preview();
    captionEditor.showModal();
    byId('applyText').onclick = () => {
      if (!captionEditor.open) return;
      const edits = prepareText([draft], captionError);
      if (!edits) return;
      applyPhotoText(captionEditor, edits);
      const buttons = list.querySelectorAll('.editText');
      (buttons[index] ?? buttons[index - 1] ?? byId('chooseCovers')).focus();
    };
  };
  return button;
}

byId('cancelText').onclick = () => captionEditor.close();
captionEditor.onclose = () => {
  if (captionEditor.open) return;
  byId('applyText').onclick = null;
  release([captionPhoto]);
  captionPhoto.removeAttribute('src');
  byId('captionFields').replaceChildren();
  byId('captionPreview').replaceChildren();
};

const bulkEditor = byId('bulkEditor');
const bulkError = byId('bulkError');
const bulkReview = byId('bulkReview');
const selectPhotos = byId('selectPhotos');

function bulkField(container, key, file) {
  const label = document.createElement('label');
  label.className = 'position';
  const mode = document.createElement('select');
  mode.autocomplete = 'off';
  const title = textLabels[key] + (file ? ' for ' + file : '');
  label.append(title, mode);
  for (const option of ['Keep', 'Replace', 'Clear', 'Use site text']) mode.add(new Option(option));
  const input = document.createElement('textarea');
  input.setAttribute('aria-label', 'New ' + title);
  input.rows = 2;
  input.autocomplete = 'off';
  input.spellcheck = false;
  input.hidden = true;
  mode.onchange = () => { input.hidden = mode.value !== 'Replace'; };
  container.append(label, input);
  return draft => {
    if (mode.value === 'Use site text') delete draft[key];
    if (mode.value === 'Clear') draft[key] = '';
    if (mode.value === 'Replace') {
      if (!input.value.trim()) {
        bulkError.textContent = 'Enter text for ' + title + ' or choose Clear.';
        input.focus();
        return false;
      }
      draft[key] = input.value;
    }
    return true;
  };
}

function reviewChange(draft) {
  const item = document.createElement('li');
  item.textContent = draft.file;
  const before = savedText(draft.file);
  for (const [key, label] of Object.entries(textLabels)) {
    if (before?.[key] === draft[key]) continue;
    const line = document.createElement('p');
    const value = text => text?.trim() ? '“' + text + '”' : textValue(key, text);
    line.textContent = label + ' · ' + value(before?.[key]) + ' → ' + value(draft[key]);
    item.append(line);
  }
  if (!draft.alt?.trim() && (draft.description?.trim() || draft.caption?.trim())) {
    const warning = document.createElement('p');
    warning.textContent = 'No Studio alt text. Screen readers may use the description or title.';
    item.append(warning);
  }
  return item;
}

byId('bulkText').onclick = () => {
  const gallery = activeGallery.id;
  const selection = new Map(photoSequence().map(photo => [photo.name, photo.image]));
  for (const entry of settings.photoText ?? []) {
    if (entry.gallery === gallery && !selection.has(entry.file)) selection.set(entry.file, null);
  }
  const shared = byId('sharedFields');
  const list = byId('bulkPhotos');
  shared.replaceChildren();
  list.replaceChildren();
  const fields = ['caption', 'description', 'copyright'].map(key => bulkField(shared, key));
  const rows = [];
  const update = () => {
    const count = rows.filter(row => row.check.checked).length;
    selectPhotos.checked = count === rows.length;
    selectPhotos.indeterminate = count > 0 && count < rows.length;
    byId('selectedCount').textContent = count + ' of ' + rows.length + ' selected';
    byId('reviewBulk').disabled = !count;
  };
  for (const [file, image] of selection) {
    const row = document.createElement('li');
    const label = document.createElement('label');
    label.className = 'sample';
    const check = document.createElement('input');
    check.type = 'checkbox';
    check.autocomplete = 'off';
    label.append(check);
    if (image) {
      const canvas = image.cloneNode();
      canvas.getContext('2d').drawImage(image, 0, 0);
      label.append(canvas);
    }
    label.append(file);
    const alt = document.createElement('div');
    alt.hidden = true;
    const entry = { check, file };
    entry.toggle = () => {
      alt.hidden = !check.checked;
      if (check.checked) entry.editAlt ??= bulkField(alt, 'alt', file);
    };
    check.onchange = () => {
      entry.toggle();
      update();
    };
    rows.push(entry);
    row.append(label, alt);
    list.append(row);
  }
  selectPhotos.onchange = () => {
    const checked = selectPhotos.checked;
    for (const row of rows) {
      row.check.checked = checked;
      row.toggle();
    }
    update();
  };
  update();

  const show = drafts => {
    bulkError.textContent = '';
    byId('bulkTitle').textContent = (drafts ? 'Review changes (' + drafts.length + ')' :
      'Edit multiple photos') + ' · ' + gallery;
    byId('bulkDraft').hidden = byId('reviewBulk').hidden = Boolean(drafts);
    bulkReview.hidden = byId('applyBulk').hidden = byId('backBulk').hidden = !drafts;
    bulkReview.querySelector('ol').replaceChildren(...(drafts ?? []).map(reviewChange));
    if (!bulkEditor.open) bulkEditor.showModal();
    byId('bulkTitle').focus();
    bulkEditor.scrollTop = 0;
  };
  show();
  byId('backBulk').onclick = () => show();
  byId('reviewBulk').onclick = () => {
    const drafts = [];
    for (const { check, file, editAlt } of rows) {
      if (!check.checked) continue;
      const before = savedText(file);
      const draft = { ...before, gallery, file };
      if (!fields.every(edit => edit(draft)) || !editAlt(draft)) return;
      if (Object.keys(textLabels).some(key => before?.[key] !== draft[key])) drafts.push(draft);
    }
    if (!drafts.length) {
      bulkError.textContent = 'Choose at least one change for the selected photos.';
      return;
    }
    const edits = prepareText(drafts, bulkError);
    if (!edits) return;
    show(drafts);
    byId('applyBulk').onclick = () => {
      if (!bulkEditor.open || bulkReview.hidden) return;
      applyPhotoText(bulkEditor, edits);
      (byId('bulkText').hidden ? byId('chooseCovers') : byId('bulkText')).focus();
    };
  };
};

byId('cancelBulk').onclick = () => bulkEditor.close();
bulkEditor.onclose = () => {
  if (bulkEditor.open) return;
  selectPhotos.onchange = null;
  for (const id of ['backBulk', 'reviewBulk', 'applyBulk']) byId(id).onclick = null;
  byId('sharedFields').replaceChildren();
  byId('bulkPhotos').replaceChildren();
  bulkReview.querySelector('ol').replaceChildren();
  byId('bulkTitle').textContent = bulkError.textContent = byId('selectedCount').textContent = '';
};
