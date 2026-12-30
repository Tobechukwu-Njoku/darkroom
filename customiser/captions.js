'use strict';

const captionEditor = byId('captionEditor');
const captionPhoto = byId('captionPhoto');
const captionError = byId('captionError');
const missingText = byId('missingText');

function savedText(name, gallery = activeGallery) {
  return settings.photoText?.find(entry => entry.gallery === gallery.id && entry.file === name);
}

function describeText(container, text) {
  container.replaceChildren();
  for (const [key, label] of Object.entries(textLabels)) {
    const line = document.createElement('p');
    line.textContent = label + ' · ' + (text[key] === undefined ? 'Use site text' :
      text[key].trim() || (key === 'alt' ? 'Use fallback' : 'Clear'));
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
      const edits = (settings.photoText ?? []).slice();
      const hasText = Object.keys(textLabels).some(key => Object.hasOwn(draft, key));
      if (!Object.values(draft).every(validText)) {
        captionError.textContent = 'Remove control characters such as tabs before applying.';
        return;
      }
      if (saved) edits.splice(edits.indexOf(saved), 1, ...(hasText ? [draft] : []));
      else if (hasText) edits.push(draft);
      const next = { ...settings, photoText: edits.length ? edits : undefined };
      const size = data => new Blob([JSON.stringify(data)]).size;
      if (size(next) > maxBytes && size(next) > size(settings)) {
        captionError.textContent = 'These settings exceed 16 KiB. Shorten the text before applying.';
        return;
      }
      if (edits.length) settings.photoText = edits;
      else delete settings.photoText;
      captionEditor.close();
      showImages();
      save();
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
