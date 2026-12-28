'use strict';

const galleryInput = byId('galleryId');
const galleryList = byId('galleryList');
const order = byId('useGalleryOrder');
const layout = byId('layout');
for (const name of layouts) {
  layout.add(new Option(title(name), name));
  byId('builtins').append(new Option(title(name), name));
}

function openOrganiser() {
  byId('organiser').querySelector('details').open = Boolean(settings.galleries?.length);
  selectGallery(settings.galleries?.[0]);
}

function selectGallery(gallery) {
  // Keep the photo picker local to the gallery where it was opened.
  if (gallery !== activeGallery) {
    ++revision.pictures;
    release(photos);
    photos = samples;
    automatic = sunset;
    activeGallery = gallery;
  }
  galleryInput.value = '';
  byId('galleryStatus').textContent = '';
  byId('gallerySettings').hidden = !gallery;
  galleryList.replaceChildren();
  if (gallery) {
    const entries = settings.galleries;
    for (const [index, entry] of entries.entries()) {
      const item = document.createElement('li');
      const button = document.createElement('button');
      button.textContent = entry.id;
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
    order.checked = Boolean(settings.useGalleryOrder);
    layout.value = gallery.layout ?? '';
    byId('editing').textContent = 'Editing ' + gallery.id;
    byId('galleryStatus').textContent = gallery.id + ' · ' + (index + 1) + ' of ' + entries.length;
  }
  showImages();
}

byId('addGallery').onclick = () => {
  // Read only the route. Never fetch the link or save the site address.
  const value = galleryInput.value.trim();
  const id = value.match(/^(?:https?:\/\/[^/?#]+\/|\/)?([a-z0-9_-]+)\/?(?:[?#].*)?$/i)?.[1];
  if (!galleryId(id)) {
    byId('galleryStatus').textContent = 'Use a gallery link from the site map, such as /featured.';
    galleryInput.focus();
    return;
  }
  const entries = settings.galleries ??= [];
  const existing = entries.find(entry => entry.id === id);
  const gallery = existing ?? { id };
  if (!existing) entries.push(gallery);
  selectGallery(gallery);
  save();
  galleryInput.focus();
};
galleryInput.onkeydown = event => {
  if (event.key === 'Enter') byId('addGallery').click();
};

function move(offset) {
  const entries = settings.galleries;
  const index = entries.indexOf(activeGallery);
  const target = index + offset;
  [entries[index], entries[target]] = [entries[target], entries[index]];
  settings.useGalleryOrder = true;
  selectGallery(activeGallery);
  save();
  if (target === 0 || target === entries.length - 1) galleryList.children[target].firstChild.focus();
}
byId('earlier').onclick = () => move(-1);
byId('later').onclick = () => move(1);
byId('forget').onclick = () => {
  const entries = settings.galleries;
  const index = entries.indexOf(activeGallery);
  entries.splice(index, 1);
  if (!entries.length) {
    delete settings.galleries;
    delete settings.useGalleryOrder;
  }
  selectGallery(entries[index] ?? entries.at(-1));
  save();
  galleryInput.focus();
};
order.onchange = () => {
  settings.useGalleryOrder = order.checked;
  save();
};
layout.onchange = () => {
  if (layout.value) activeGallery.layout = layout.value;
  else delete activeGallery.layout;
  showImages();
  save();
};

byId('chooseCovers').onclick = () => byId('pictures').click();
byId('clearCover').onclick = () => {
  delete activeGallery.cover;
  showCovers();
  save();
  byId('chooseCovers').focus();
};

function showCovers() {
  const covers = byId('covers');
  covers.replaceChildren();
  if (!activeGallery) return;
  const chosen = activeGallery.cover;
  byId('currentCover').textContent = chosen ? 'Selected · ' + chosen : 'Default cover';
  byId('clearCover').disabled = !chosen;
  for (const [index, photo] of photos.entries()) {
    if (!photo.name) continue;
    const button = document.createElement('button');
    const thumbnail = new Image();
    thumbnail.src = photo.src;
    thumbnail.alt = '';
    const label = document.createElement('span');
    label.textContent = photo.name;
    button.append(thumbnail, label);
    button.disabled = !coverName(photo.name);
    button.setAttribute('aria-pressed', chosen === photo.name);
    button.onclick = () => {
      activeGallery.cover = photo.name;
      showCovers();
      save();
      covers.children[index].focus();
    };
    covers.append(button);
  }
  updatePalette();
}

openOrganiser();
frame.srcdoc = '<!doctype html><html lang="en"><title>Gallery</title>' +
  byId('portfolio').innerHTML + '</html>';
