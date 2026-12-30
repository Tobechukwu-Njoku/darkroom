'use strict';

let galleryInput = byId('galleryId');
const galleryList = byId('galleryList');
const order = byId('useGalleryOrder');
const layout = byId('layout');
for (const name of layouts) {
  layout.add(new Option(title(name), name));
  byId('builtins').append(new Option(title(name), name));
}

// Viewing a folder must not create settings, even with an imported gallery order.
let entries = [];
let explicit = new Set();
let previews = new Map();

function clearGalleryPreviews() {
  closePortfolio();
  cancelFolder();
  previews.clear();
}

function openOrganiser() {
  clearGalleryPreviews();
  galleryInput = freshTextField(galleryInput);
  byId('captionTitle').textContent = captionError.textContent = '';
  byId('focusTitle').textContent = byId('focusHelp').textContent = '';
  target.style.removeProperty('--ratio');
  setPoint(50, 50);
  entries = (settings.galleries ?? []).slice();
  explicit = new Set(entries);
  appendTextGalleries();
  byId('organiser').open = Boolean(entries.length);
  selectGallery(entries[0], true);
}

function appendTextGalleries() {
  const seen = new Set(entries.map(entry => entry.id));
  for (const { gallery } of settings.photoText ?? []) {
    if (!seen.has(gallery)) entries.push({ id: gallery });
    seen.add(gallery);
  }
}

function showFolder(found) {
  previews = found;
  entries = (settings.galleries ?? []).slice();
  const saved = new Set(entries.map(entry => entry.id));
  for (const id of found.keys()) {
    if (!saved.has(id)) entries.push({ id });
  }
  appendTextGalleries();
  byId('organiser').open = true;
  byId('samples').hidden = false;
  selectGallery(entries.find(entry => entry.id === activeGallery?.id && found.has(entry.id)) ??
    entries.find(entry => found.has(entry.id)), true);
}

function syncGallerySettings() {
  const saved = entries.filter(entry => explicit.has(entry) || Object.keys(entry).length > 1);
  if (saved.length) settings.galleries = saved;
  else {
    // Preview-only entries cannot keep an order alive for a later edit.
    delete settings.galleries;
    delete settings.useGalleryOrder;
    order.checked = false;
  }
}

function saveGallery() {
  syncGallerySettings();
  save();
}

function selectGallery(gallery, reload = false) {
  if (reload || gallery !== activeGallery) {
    ++revision.pictures;
    photos = previews.get(gallery?.id)?.photos ?? samples;
    automatic = sunset;
    activeGallery = gallery;
  }
  galleryInput.value = '';
  byId('galleryStatus').textContent = '';
  byId('gallerySettings').hidden = !gallery;
  galleryList.replaceChildren();
  order.checked = Boolean(settings.useGalleryOrder);
  layout.value = gallery?.layout ?? '';
  byId('editing').textContent = gallery ? 'Editing ' + gallery.id : '';
  if (gallery) {
    for (const [index, entry] of entries.entries()) {
      const item = document.createElement('li');
      const button = document.createElement('button');
      const folder = previews.get(entry.id)?.folder;
      button.textContent = folder && folder !== entry.id ? folder + ' · ' + entry.id : entry.id;
      button.setAttribute('aria-pressed', entry === gallery);
      button.onclick = () => {
        selectGallery(entry);
        galleryList.children[index].firstChild.focus();
      };
      item.append(button);
      galleryList.append(item);
    }
    const index = entries.indexOf(gallery);
    byId('earlier').disabled = index === 0;
    byId('later').disabled = index === entries.length - 1;
    byId('galleryStatus').textContent = gallery.id + ' · ' + (index + 1) + ' of ' + entries.length;
  }
  showImages();
}

function openGallery(forText) {
  // Read only the route. Never fetch the link or save the site address.
  const value = galleryInput.value.trim();
  const id = value.match(/^(?:https?:\/\/[^/?#]+\/|\/)?([a-z0-9_-]+)\/?(?:[?#].*)?$/i)?.[1];
  if (!galleryId(id)) {
    byId('galleryStatus').textContent = 'Use a gallery link from the site map, such as /featured.';
    galleryInput.focus();
    return;
  }
  const existing = entries.find(entry => entry.id === id);
  const gallery = existing ?? { id };
  if (!existing) entries.push(gallery);
  selectGallery(gallery);
  if (forText) {
    // As with a folder preview, text alone must never assign a gallery rank.
    byId('chooseCovers').focus();
    return;
  }
  explicit.add(gallery);
  saveGallery();
  galleryInput.focus();
}
byId('addGallery').onclick = () => openGallery(false);
byId('textGallery').onclick = () => openGallery(true);
galleryInput.onkeydown = event => {
  if (event.key === 'Enter') byId('addGallery').click();
};

function move(offset) {
  const index = entries.indexOf(activeGallery);
  const target = index + offset;
  [entries[index], entries[target]] = [entries[target], entries[index]];
  settings.useGalleryOrder = true;
  explicit = new Set(entries);
  selectGallery(activeGallery);
  saveGallery();
  if (target === 0 || target === entries.length - 1) galleryList.children[target].firstChild.focus();
}
byId('earlier').onclick = () => move(-1);
byId('later').onclick = () => move(1);
byId('forget').onclick = () => {
  cancelFolder();
  if (settings.photoText?.some(entry => entry.gallery === activeGallery.id)) {
    settings.photoText = settings.photoText.filter(entry => entry.gallery !== activeGallery.id);
    if (!settings.photoText.length) delete settings.photoText;
  }
  previews.delete(activeGallery.id);
  explicit.delete(activeGallery);
  const index = entries.indexOf(activeGallery);
  entries.splice(index, 1);
  selectGallery(entries[index] ?? entries.at(-1));
  saveGallery();
  galleryInput.focus();
};
order.onchange = () => {
  settings.useGalleryOrder = order.checked;
  if (order.checked) explicit = new Set(entries);
  saveGallery();
};
layout.onchange = () => {
  if (layout.value) activeGallery.layout = layout.value;
  else delete activeGallery.layout;
  showImages();
  saveGallery();
};

byId('chooseCovers').onclick = () => byId('pictures').click();
byId('clearCover').onclick = () => {
  delete activeGallery.cover;
  showCovers();
  saveGallery();
  byId('chooseCovers').focus();
};

const covers = byId('covers');
const useOrder = byId('usePhotoOrder');
const clearOrder = byId('clearPhotoOrder');
const orderStatus = byId('orderStatus');

clearOrder.onclick = () => {
  delete activeGallery.photoOrder;
  showImages();
  saveGallery();
  byId('chooseCovers').focus();
};

// Keep imported choices even when this selection contains only some of
// their thumbnails. The picker order is just a preview until explicitly saved.
function photoSequence(gallery = activeGallery, selection = photos) {
  const local = new Map();
  if (selection !== samples) {
    for (const photo of selection) local.set(photo.name, photo);
  }
  const names = new Set([...(gallery.photoOrder ?? []), ...local.keys()]);
  return [...names].map(name => local.get(name) ?? { name });
}

function saveOrder(names) {
  activeGallery.photoOrder = names;
  showImages();
  saveGallery();
}

useOrder.onclick = () => {
  saveOrder(photoSequence().map(photo => photo.name));
  clearOrder.focus();
};

const focal = byId('focal');
const target = byId('focusTarget');
const horizontal = byId('focusX');
const vertical = byId('focusY');
const missing = byId('missingPoints');

function previewPoint() {
  for (const [axis, input] of [['x', horizontal], ['y', vertical]]) {
    const value = input.value + '%';
    focal.style.setProperty('--' + axis, value);
    input.nextElementSibling.textContent = value;
    input.setAttribute('aria-valuetext', value + (axis === 'x' ? ' from left' : ' from top'));
  }
}

function setPoint(x, y) {
  horizontal.value = x;
  vertical.value = y;
  previewPoint();
}

horizontal.oninput = vertical.oninput = previewPoint;
target.onclick = event => {
  const box = target.getBoundingClientRect();
  setPoint(Math.round(100 * (event.clientX - box.left) / box.width),
    Math.round(100 * (event.clientY - box.top) / box.height));
};
byId('resetPoint').onclick = () => setPoint(50, 50);
byId('cancelPoint').onclick = () => focal.close();
focal.onclose = () => {
  if (focal.open) return;
  byId('applyPoint').onclick = null;
  for (const img of focal.querySelectorAll('img')) {
    release([img]);
    img.removeAttribute('src');
  }
};

function pointButton(photo, list, index) {
  const { name, file } = photo;
  const button = document.createElement('button');
  const label = list === covers ? 'Focal point' : name;
  const point = activeGallery.focalPoints?.[name];
  button.className = point ? 'point saved' : 'point';
  button.textContent = label + (point ? ' · ' + point.join('%, ') + '%' : '');
  button.setAttribute('aria-label', 'Focal point for ' + name);
  button.setAttribute('aria-haspopup', 'dialog');
  button.onclick = () => {
    byId('focusTitle').textContent = 'Focal point · ' + name;
    byId('focusHelp').textContent = file
      ? 'Tap or click the subject, or use the sliders with the arrow keys.'
      : 'Choose this photo again to preview it. Percentages start at the top left.';
    byId('focusImages').hidden = !file;
    if (file) {
      target.style.setProperty('--ratio', photo.ratio);
      for (const img of focal.querySelectorAll('img')) img.src = URL.createObjectURL(file);
    }
    setPoint(...(point ?? [50, 50]));
    focal.showModal();
    byId('applyPoint').onclick = () => {
      const x = horizontal.valueAsNumber;
      const y = vertical.valueAsNumber;
      if (x === 50 && y === 50) {
        delete activeGallery.focalPoints?.[name];
        if (!Object.keys(activeGallery.focalPoints ?? {}).length) delete activeGallery.focalPoints;
      } else {
        (activeGallery.focalPoints ??= {})[name] = [x, y];
      }
      focal.close();
      showCovers();
      saveGallery();
      // Reset can remove an imported point. Prefer its next neighbour, then the previous one.
      const controls = list.querySelectorAll('.point');
      (controls[index] ?? controls[index - 1] ?? byId('chooseCovers')).focus();
    };
  };
  return button;
}

function showCovers() {
  // A pending file selection or import may finish while the dialog is open.
  focal.close();
  captionEditor.close();
  bulkEditor.close();
  byId('bulkText').hidden = true;
  covers.replaceChildren();
  if (!activeGallery) {
    byId('currentCover').textContent = orderStatus.textContent = '';
    for (const section of [missing, missingText]) {
      section.hidden = true;
      section.querySelector('.actions').replaceChildren();
    }
    return photos;
  }
  const chosen = activeGallery.cover;
  byId('currentCover').textContent = chosen ? 'Selected · ' + chosen : 'Default cover';
  byId('clearCover').disabled = !chosen;
  const sequence = photoSequence();
  const saved = activeGallery.photoOrder?.length ?? 0;
  useOrder.disabled = sequence.length === saved;
  clearOrder.disabled = !saved;
  orderStatus.textContent = saved ? saved + ' in custom order.' : 'Using site order.';
  if (sequence.length > saved) orderStatus.textContent += ' New selections are preview only until you move a photo or choose Use this order.';

  function movePhoto(from, to) {
    if (from === to) return;
    const names = sequence.map(photo => photo.name);
    names.splice(to, 0, ...names.splice(from, 1));
    saveOrder(names);
    orderStatus.textContent = names[to] + ' · ' + (to + 1) + ' of ' + names.length;
    // Keep keyboard focus with the photo, even at the ends of the list.
    const forward = to === 0 || (to > from && to < names.length - 1);
    const control = covers.children[to].querySelector(forward ? '.down' : '.up');
    control.focus();
    control.scrollIntoView({ block: 'nearest' });
  }

  let dragging;
  for (const [index, photo] of sequence.entries()) {
    const row = document.createElement('li');
    row.draggable = true;
    row.ondragstart = event => {
      dragging = index;
      event.dataTransfer.effectAllowed = 'move';
      event.dataTransfer.setData('text/plain', String(index));
    };
    row.ondragover = event => {
      if (dragging === undefined || dragging === index) return;
      event.preventDefault();
      row.classList.add('target');
    };
    row.ondragleave = () => row.classList.remove('target');
    row.ondragend = () => {
      dragging = undefined;
      covers.querySelectorAll('.target').forEach(item => item.classList.remove('target'));
    };
    row.ondrop = event => {
      event.preventDefault();
      if (dragging !== undefined) movePhoto(dragging, index);
    };
    const button = document.createElement('button');
    button.className = 'cover';
    button.setAttribute('aria-label', 'Use ' + photo.name + ' as cover');
    if (photo.image) button.append(photo.image);
    const label = document.createElement('span');
    label.textContent = photo.name;
    button.append(label);
    button.setAttribute('aria-pressed', chosen === photo.name);
    button.onclick = () => {
      activeGallery.cover = photo.name;
      showCovers();
      saveGallery();
      covers.children[index].querySelector('.cover').focus();
    };
    row.append(button);
    for (const [direction, offset, arrow] of [['up', -1, '↑'], ['down', 1, '↓']]) {
      const control = document.createElement('button');
      control.className = direction;
      control.textContent = arrow;
      control.setAttribute('aria-label', 'Move ' + photo.name + ' ' + direction);
      const target = index + offset;
      control.disabled = !sequence[target];
      control.onclick = () => movePhoto(index, target);
      row.append(control);
    }
    const actions = document.createElement('div');
    actions.className = 'actions';
    actions.append(textButton(photo, covers, index), pointButton(photo, covers, index));
    row.append(actions);
    covers.append(row);
  }
  // Never fold names from focal points into an explicit photo order.
  const listed = new Set(sequence.map(photo => photo.name));
  showMissingText(listed);
  byId('bulkText').hidden = !listed.size && missingText.hidden;
  const others = Object.keys(activeGallery.focalPoints ?? {}).filter(name => !listed.has(name));
  missing.hidden = !others.length;
  missing.querySelector('.actions').replaceChildren(
    ...others.map((name, index) => pointButton({ name }, missing, index)));
  updatePalette();
  return photos === samples ? samples : sequence.filter(photo => photo.file).slice(0, 3);
}

openOrganiser();
frame.srcdoc = '<!doctype html><html lang="en"><title>Gallery</title>' +
  byId('portfolio').innerHTML + '</html>';
