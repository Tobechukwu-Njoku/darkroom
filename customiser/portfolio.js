'use strict';

const portfolioDialog = byId('fullPreview');
const browseStage = byId('browseStage');
const browseGallery = byId('browseGallery');
let disposePortfolio;

function closePortfolio() {
  disposePortfolio?.();
  disposePortfolio = undefined;
  browseStage.replaceChildren();
  browseGallery.replaceChildren();
  portfolioDialog.close();
}

// Keep originals only in the viewport, including for galleries with thousands
// of photos. Very dense rows can use the existing stills until a slot opens.
function visiblePhotos(doc) {
  const files = new WeakMap();
  const visible = new Set();
  const originals = new Map();
  const pending = new Set();
  let stopped = false;

  function fill() {
    for (const img of visible) {
      if (originals.has(img)) continue;
      const photo = files.get(img);
      if (originals.size >= 8 || pending.size >= 2) {
        if (!img.hasAttribute('src')) img.src = photo.image.toDataURL();
        continue;
      }
      const url = URL.createObjectURL(photo.file);
      originals.set(img, url);
      pending.add(img);
      img.src = url;
      img.decode().then(() => {
        if (originals.get(img) === url) placeWatermark(img);
      }, () => {
        if (originals.get(img) !== url) return;
        img.setAttribute('aria-label', 'Photo unavailable · ' + photo.name);
        img.parentElement.classList.add('unavailable');
      }).finally(() => {
        if (originals.get(img) !== url) return;
        pending.delete(img);
        fill();
      });
    }
  }

  function remove(img) {
    visible.delete(img);
    pending.delete(img);
    if (originals.has(img)) URL.revokeObjectURL(originals.get(img));
    originals.delete(img);
    img.removeAttribute('src');
    img.removeAttribute('aria-label');
    img.nextElementSibling.hidden = true;
    img.parentElement.classList.remove('unavailable');
  }

  const observer = new doc.defaultView.IntersectionObserver(changes => {
    if (stopped) return;
    for (const { target, isIntersecting } of changes) {
      if (isIntersecting) visible.add(target);
      else remove(target);
    }
    fill();
  });
  return {
    watch(tile, photo) {
      const img = tile.querySelector('img');
      img.onload = () => {
        if (visible.has(img) && !originals.has(img)) placeWatermark(img);
      };
      files.set(img, photo);
      observer.observe(img);
    },
    stop() {
      stopped = true;
      observer.disconnect();
      visible.forEach(remove);
    },
  };
}

// Navigation has its own selection. Never call selectGallery, assign ranks
// or merge missing filenames into an order while just browsing.
function localAlbums() {
  const ranks = new Map();
  if (settings.useGalleryOrder) {
    settings.galleries?.forEach(({ id }, index) => ranks.set(id, index));
  }
  const rank = gallery => ranks.get(gallery.id) ?? ranks.size;
  const folder = gallery => previews.get(gallery.id).folder ?? gallery.id;
  const selected = selectedFolders();
  return entries.filter(gallery => previews.has(gallery.id))
    .sort((a, b) => rank(a) - rank(b) || folderOrder(folder(a), folder(b)))
    .map(gallery => {
      const local = previews.get(gallery.id).photos;
      const photos = photoSequence(gallery, local).filter(photo => photo.file);
      const omitted = publishing.value === 'builtins' && !selected.includes(gallery.id);
      return { gallery, photos, cover: previewCover(gallery, local),
        name: folder(gallery), label: folder(gallery) + (omitted ? ' · Not selected' : '') };
    });
}

byId('browse').onclick = () => {
  const albums = localAlbums();
  if (!albums.length) return;
  const view = document.createElement('iframe');
  view.title = 'Browse local portfolio';
  let phone = mobile;
  let images;
  let backToGallery;
  const wide = byId('widePreview');
  const narrow = byId('phonePreview');
  function resize() {
    const width = phone ? 390 : Math.max(1120, browseStage.clientWidth);
    const scale = Math.min(1, browseStage.clientWidth / width);
    view.style.width = width + 'px';
    view.style.height = Math.floor(browseStage.clientHeight / scale) + 'px';
    view.style.left = (browseStage.clientWidth - width * scale) / 2 + 'px';
    view.style.transform = 'scale(' + scale + ')';
    wide.setAttribute('aria-pressed', !phone);
    narrow.setAttribute('aria-pressed', phone);
  }
  const observer = new ResizeObserver(resize);
  wide.onclick = () => { phone = false; resize(); };
  narrow.onclick = () => { phone = true; resize(); };
  byId('exitPreview').onclick = closePortfolio;
  portfolioDialog.oncancel = event => {
    event.preventDefault();
    if (backToGallery) backToGallery();
    else closePortfolio();
  };
  disposePortfolio = () => {
    observer.disconnect();
    images?.stop();
    wide.onclick = narrow.onclick = view.onload = browseGallery.onchange = portfolioDialog.oncancel = null;
  };
  browseGallery.add(new Option('All covers', ''));
  for (const album of albums) browseGallery.add(new Option(album.label, album.gallery.id));
  view.onload = () => {
    const doc = view.contentDocument;
    const header = doc.querySelector('.site-header');
    const page = doc.querySelector('.page');
    const book = doc.querySelector('#tiles');
    const nav = header.querySelector('nav');
    const menu = nav.querySelector('.menu');
    const title = page.querySelector('h1');
    title.tabIndex = -1;
    doc.body.className = 'browsing';
    page.querySelector('.intro__tagline').hidden = true;
    nav.inert = false;
    menu.setAttribute('aria-label', 'All covers');
    menu.onclick = () => show();

    function button(label, action) {
      const control = doc.createElement('button');
      control.textContent = label;
      control.onclick = action;
      return control;
    }

    function show(album, returnIndex) {
      backToGallery = undefined;
      images?.stop();
      images = visiblePhotos(doc);
      doc.querySelector('.single')?.remove();
      header.hidden = page.hidden = false;
      browseGallery.value = album?.gallery.id ?? '';
      const links = nav.querySelector('ul');
      links.replaceChildren();
      for (const target of [undefined, ...albums]) {
        const item = doc.createElement('li');
        const link = button(target?.name ?? 'All covers', () => show(target));
        link.className = 'nav__link';
        if (target === album) link.setAttribute('aria-current', 'page');
        item.append(link);
        links.append(item);
      }
      title.textContent = album?.name ?? 'Galleries';
      page.querySelector('.intro__index').textContent = album
        ? (albums.indexOf(album) + 1) + ' / ' + albums.length : 'Local portfolio';
      book.replaceChildren();
      const layout = album ? previewLayout(album.gallery) : 'featured';
      stylePreview(doc, layout, () => localPalette(album?.cover));
      if (!album) {
        book.className = albums.length === 2 ? 'covers covers--pair' : 'covers';
        page.classList.add('home');
        for (const target of albums) {
          const { gallery, cover } = target;
          const card = button('', () => show(target));
          card.className = 'cover';
          const crop = doc.createElement('span');
          crop.className = 'crop';
          const [x, y] = gallery.focalPoints?.[cover.name] ?? [50, 50];
          crop.style.setProperty('--x', x + '%');
          crop.style.setProperty('--y', y + '%');
          crop.style.setProperty('--r', cover.ratio);
          crop.append(previewTile(doc, cover, gallery).firstChild);
          const label = doc.createElement('span');
          label.textContent = target.label;
          card.append(crop, label);
          book.append(card);
          images.watch(card, cover);
        }
      } else {
        page.classList.remove('home');
        book.className = layout === 'film' ? 'roll' : 'book ' + layout;
        const tiles = album.photos.map((photo, index) => {
          const tile = previewTile(doc, photo, album.gallery, () => shot(album, index));
          images.watch(tile, photo);
          return tile;
        });
        arrange(book, tiles, layout, album.photos.map(photo => photo.ratio));
      }
      if (returnIndex !== undefined) {
        const tile = book.querySelectorAll('button.frame')[returnIndex];
        tile.focus();
        tile.scrollIntoView({ block: 'center' });
      } else {
        doc.defaultView.scrollTo(0, 0);
        title.focus({ preventScroll: true });
      }
    }

    function shot(album, index) {
      const { photos, gallery } = album;
      const photo = photos[index];
      const text = savedText(photo.name, gallery);
      images.stop();
      images = visiblePhotos(doc);
      header.hidden = page.hidden = true;
      const figure = previewTile(doc, photo, gallery);
      figure.className = 'single ph ' + previewLayout(gallery);
      const area = doc.createElement('div');
      area.className = 'photo-area';
      area.append(figure.firstChild);
      const legend = doc.createElement('figcaption');
      const credit = text?.copyright?.trim();
      legend.textContent = [text?.caption, text?.description, credit && 'Copyright · ' + credit]
        .filter(Boolean).join('\n') || photo.name;
      legend.tabIndex = 0;
      const bar = doc.createElement('div');
      bar.className = 'bar';
      backToGallery = () => show(album, index);
      const back = button('Gallery', backToGallery);
      const move = offset => shot(album, (index + offset + photos.length) % photos.length);
      bar.append(back);
      if (photos.length > 1) bar.append(button('Previous', () => move(-1)), button('Next', () => move(1)));
      bar.append((index + 1) + ' / ' + photos.length);
      figure.replaceChildren(bar, area, legend);
      const previous = doc.querySelector('.single');
      const focus = previous ? [...previous.querySelectorAll('button')].indexOf(doc.activeElement) : 0;
      previous?.remove();
      doc.body.append(figure);
      images.watch(figure, photo);
      (bar.children[focus] ?? back).focus();
      figure.onkeydown = event => {
        if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
          event.preventDefault();
          move(event.key === 'ArrowRight' ? 1 : -1);
        }
      };
    }

    doc.onkeydown = event => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      if (backToGallery) backToGallery();
      else closePortfolio();
    };
    browseGallery.onchange = () => show(albums.find(album => album.gallery.id === browseGallery.value));
    show();
  };
  view.srcdoc = frame.srcdoc;
  browseStage.append(view);
  portfolioDialog.showModal();
  resize();
  observer.observe(browseStage);
};
