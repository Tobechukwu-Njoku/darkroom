'use strict';

// Keep the public site stylesheet in its own viewport. A srcdoc document
// inherits this file's origin, even when local files have opaque origins.
const frame = document.querySelector('iframe');
const stage = document.querySelector('.stage');
const screenBox = document.querySelector('.screen');
let preview;
let mobile = window.innerWidth <= 820;

function fit() {
  const width = mobile ? 390 : Math.max(1120, stage.clientWidth);
  const scale = Math.min(1, stage.clientWidth / width);
  const height = mobile ? 780 : Math.max(800, Math.ceil(stage.clientHeight / scale));
  frame.style.width = width + 'px';
  frame.style.height = height + 'px';
  frame.style.transform = `scale(${scale})`;
  screenBox.style.width = width * scale + 'px';
  screenBox.style.height = Math.min(stage.clientHeight, height * scale) + 'px';
  screenBox.style.overflowY = 'auto';
  byId('desktop').setAttribute('aria-pressed', !mobile);
  byId('mobile').setAttribute('aria-pressed', mobile);
}

for (const id of ['desktop', 'mobile']) {
  byId(id).onclick = () => {
    mobile = id === 'mobile';
    fit();
    screenBox.scrollTop = 0;
    frame.contentWindow.scrollTo(0, 0);
    revealWatermark();
  };
}
new ResizeObserver(fit).observe(stage);

const samples = [
  { src: 'customiser/shore.svg', ratio: 0.75, alt: 'Surf on a black sand beach' },
  { src: 'customiser/sunset.svg', ratio: 1.5, alt: 'Sea stacks at sunset' },
  { src: 'customiser/forest.svg', ratio: 1.5, alt: 'Mist among the firs' },
];
let photos = samples;
let activeGallery;
let logo;
let watermark;
const revision = { pictures: 0, mark: 0, watermark: 0 };

function sampleWatermark() {
  const canvas = document.createElement('canvas');
  canvas.width = 480;
  canvas.height = 128;
  const ctx = canvas.getContext('2d');
  ctx.fillStyle = 'white';
  ctx.font = 'italic 112px Georgia, serif';
  ctx.textAlign = 'center';
  ctx.fillText('© Studio', 240, 102, 470);
  return { src: canvas.toDataURL(), naturalWidth: canvas.width, naturalHeight: canvas.height };
}

const sample = sampleWatermark();

// Fit in source pixels as in photos/watermark.rs, then scale with the tile.
// Each encoded size on the site can round to slightly different pixels.
function placeWatermark(image) {
  const layer = image.nextElementSibling;
  const { naturalWidth: width, naturalHeight: height } = image;
  layer.hidden = settings.protectOriginals === 'unmarked' ||
    !byId('showWatermark').checked || !width || !height;
  if (layer.hidden) return;
  const mark = watermark ?? sample;
  const size = byId('watermarkSize').valueAsNumber;
  const limit = n => Math.max(1, Math.floor(n * size / 100));
  const scale = Math.min(limit(width) / mark.naturalWidth, limit(height) / mark.naturalHeight);
  const w = Math.max(1, Math.round(mark.naturalWidth * scale));
  const h = Math.max(1, Math.round(mark.naturalHeight * scale));
  const margin = Math.floor(Math.min(width, height) * .03);
  const x = position.value === 'center' ? Math.floor((width - w) / 2) :
    position.value.endsWith('left') ? margin : width - w - margin;
  const y = position.value === 'center' ? Math.floor((height - h) / 2) :
    position.value.startsWith('top') ? margin : height - h - margin;
  Object.assign(layer.style, {
    backgroundImage: `url("${mark.src}")`,
    width: 100 * w / width + '%', height: 100 * h / height + '%',
    left: 100 * x / width + '%', top: 100 * y / height + '%',
    opacity: byId('watermarkOpacity').valueAsNumber / 100,
  });
}

// On a phone the sticky preview can be shorter than the gallery heading.
// Scroll only the preview so the controls stay under the user's fingers.
function revealWatermark() {
  const layer = preview?.querySelector('.watermark:not([hidden])');
  if (!layer) return;
  const rect = layer.getBoundingClientRect();
  const scale = frame.getBoundingClientRect().width / frame.offsetWidth;
  const view = frame.contentWindow;
  const header = preview.querySelector('.site-header').offsetHeight;
  const inset = Math.max(header, (view.innerHeight - rect.height) / 2);
  view.scrollTo(0, Math.max(0, view.scrollY + rect.top - inset));
  const centre = layer.getBoundingClientRect().top + rect.height / 2;
  screenBox.scrollTop = centre * scale - screenBox.clientHeight / 2;
}

// Match gallery_cover, then sample the same cell centres as photos/webp.rs.
// Browser decoding and scaling approximate the server's small WebP.
function previewCover(gallery = activeGallery, selection = photos) {
  const chosen = selection.find(photo => photo.name === gallery?.cover && photo.name);
  const named = selection.find(photo => /^cover\.[^.]+$/i.test(photo.name));
  if (chosen || named) return chosen ?? named;
  let cover = selection[0];
  let best = Infinity;
  for (const image of selection) {
    const ratio = image.ratio;
    const crop = Math.max(ratio / 1.5, 1.5 / ratio);
    if (ratio > 1 && crop < best) {
      best = crop;
      cover = image;
    }
  }
  return cover;
}

function coverPalette(cover) {
  const canvas = document.createElement('canvas');
  const scale = Math.min(1, 400 / cover.width, 2400 / cover.height);
  const w = canvas.width = Math.max(1, Math.round(cover.width * scale));
  const h = canvas.height = Math.max(1, Math.round(cover.height * scale));
  const ctx = canvas.getContext('2d');
  if (!ctx) return themes.auto;
  ctx.drawImage(cover, 0, 0, w, h);
  const pixels = ctx.getImageData(0, 0, w, h).data;
  function centres(n) {
    const cells = Math.min(n, 32);
    return Array.from({ length: cells }, (_, i) => Math.floor((2 * i + 1) * n / (2 * cells)));
  }
  const columns = centres(w);
  const sums = [0, 0, 0];
  let count = 0;
  for (const y of centres(h)) {
    for (const x of columns) {
      const start = 4 * (y * w + x);
      if (pixels[start + 3] < 224) continue;
      for (let i = 0; i < 3; i++) sums[i] += pixels[start + i];
      count++;
    }
  }
  const low = Math.min(...sums);
  const span = Math.max(...sums) - low;
  if (!count || span < 12 * count) return themes.auto;
  const tint = sums.map(sum => Math.floor(255 * (sum - low) / span));
  return shades(tint);
}

function shades(tint) {
  const shade = (base, range) => '#' + tint.map(value =>
    (base + Math.floor(value * range / 255)).toString(16).padStart(2, '0')).join('');
  return [shade(8, 16), shade(20, 22), shade(190, 48)];
}

// Local file URLs can taint a canvas. Store the sample sunset's tint here.
const sunset = shades([255, 110, 0]);
let automatic = sunset;

function localPalette(cover) {
  if (!cover) return themes.auto;
  try { return coverPalette(cover.image); }
  catch { return themes.auto; }
}

function updatePalette() {
  automatic = photos === samples ? sunset : localPalette(previewCover());
}

function previewLayout(gallery = activeGallery) {
  if (!gallery) return selectedFolders()[0] ?? 'featured';
  if (previewTemplate() && settings.galleries?.includes(gallery) && acceptsLayout(gallery)) {
    return previewTemplate().layout;
  }
  return gallery.layout ?? (layouts.includes(gallery.id) ? gallery.id : 'featured');
}

function showImages() {
  closePortfolio();
  byId('browse').hidden = !previews.size;
  if (!preview) return;
  const visible = showCovers();
  const layout = previewLayout();
  const selected = selectedFolders();
  const names = activeGallery ? entries.map(g => g.id) :
    selected.length ? selected.map(title) : ['Featured', 'Landscape', 'Urban', 'Film'];
  const index = activeGallery ? entries.indexOf(activeGallery) : 0;
  const nav = preview.querySelector('.nav__list');
  nav.replaceChildren();
  for (const [i, name] of [...names, 'About', 'Contact'].entries()) {
    const li = preview.createElement('li');
    const label = preview.createElement('span');
    label.className = 'nav__link';
    if (i === index) label.setAttribute('aria-current', 'page');
    label.textContent = name;
    li.append(label);
    nav.append(li);
  }
  const number = value => String(value).padStart(2, '0');
  preview.querySelector('.intro__title').textContent = names[index];
  preview.querySelector('.intro__index').textContent = number(index + 1) + ' / ' + number(names.length);
  preview.querySelector('.intro__tagline').hidden = Boolean(activeGallery || selected.length);
  const book = preview.querySelector('#tiles');
  release(book.querySelectorAll('img'));
  book.className = layout === 'film' ? 'roll' : 'book ' + layout;
  book.replaceChildren();
  const tiles = visible.map(photo => {
    const tile = previewTile(preview, photo, activeGallery);
    const img = tile.querySelector('img');
    img.onload = () => placeWatermark(img);
    img.src = photo.file ? URL.createObjectURL(photo.file) : photo.src;
    return tile;
  });

  arrange(book, tiles, layout, visible.map(photo => photo.ratio));
  render();
}

function previewTile(doc, photo, gallery, open) {
  const text = photo.name && gallery && savedText(photo.name, gallery);
  const tile = doc.createElement('figure');
  tile.className = 'ph';
  tile.style.setProperty('--r', photo.ratio);
  const container = doc.createElement(open ? 'button' : 'div');
  container.className = 'frame';
  if (open) container.onclick = open;
  const img = doc.createElement('img');
  img.alt = text?.alt?.trim() || text?.description?.trim() || text?.caption?.trim() ||
    (open && photo.name) || photo.alt;
  const layer = doc.createElement('span');
  layer.className = 'watermark';
  layer.hidden = true;
  container.append(img, layer);
  tile.append(container);
  const credit = !open && text?.copyright?.trim();
  if (text?.caption || credit) {
    const caption = doc.createElement('figcaption');
    caption.textContent = text.caption || '';
    if (credit) {
      if (text.caption) caption.append(doc.createElement('br'));
      caption.append('Copyright · ' + credit);
    }
    tile.append(caption);
  }
  return tile;
}

// Approximate book.rs's aspect ratio targets with bounded row choices.
function arrange(book, tiles, layout, ratios) {
  const doc = book.ownerDocument;
  if (layout === 'film') {
    book.style.setProperty('--desk', tiles.length > 3 ? 4 : 2);
    book.style.setProperty('--tab', tiles.length > 3 ? 3 : 2);
    const strip = doc.createElement('div');
    strip.className = 'strip';
    for (const [index, tile] of tiles.entries()) {
      const number = doc.createElement('span');
      number.className = 'num';
      number.textContent = String(index + 1).padStart(2, '0');
      tile.append(number);
      // Base the mark on the contained image, excluding the film border.
      const holder = tile.querySelector('.frame');
      const print = doc.createElement('div');
      print.className = 'exposure';
      print.append(...holder.children);
      holder.append(print);
      strip.append(tile);
    }
    book.append(strip);
    return;
  }
  const sum = row => row.reduce((total, r) => total + r, 0);
  const target = { featured: 2.6, fauna: 3.55, people: 1.9, landscape: 1.6, urban: 2.2 }[layout];
  const plan = [];
  plan[ratios.length] = { cost: 0 };
  for (let start = ratios.length - 1; start >= 0; start--) {
    let best = { cost: Infinity };
    for (let end = start + 1; end <= Math.min(start + 4, ratios.length); end++) {
      const row = ratios.slice(start, end);
      const single = (layout === 'featured' && start === 0) || row.some(r => r >= 2.65);
      if (single && row.length > 1) continue;
      if (row.length > 2 && ['urban', 'people'].includes(layout)) continue;
      if (layout === 'landscape' && row.length > 1 && row.some(r => r >= 1.1)) continue;
      if (row.some(r => r < (layout === 'people' ? .26 : .18) * sum(row))) continue;
      const cost = plan[end].cost + (single ? 0 : (sum(row) - target) ** 2);
      if (cost < best.cost) best = { cost, row };
    }
    plan[start] = best;
  }
  const [a, b, c] = ratios;
  const right = 1 / (1 / b + 1 / c);
  const share = a / (a + right);
  const stack = ratios.length === 3 &&
    (layout === 'featured' || (layout === 'urban' && (a + right - 1.75) ** 2 < plan[0].cost)) &&
    share >= .37 && share <= .68 && right / b >= .29 && right / c >= .29 && ratios.every(r => r < 2.65);
  const edge = { landscape: 132, fauna: 160, people: 116 }[layout] ?? 120;
  let index = 0;
  while (index < ratios.length) {
    const row = stack ? ratios : plan[index].row;
    const line = doc.createElement('div');
    line.className = stack ? 'line stack' : 'line';
    const width = stack ? a + right : sum(row);
    line.style.setProperty('--limit', Math.min(edge, (layout === 'landscape' ? 86 : 82) * width) + 'svh');
    if (stack) line.style.setProperty('--left', 'calc(' + 100 * share + '% - var(--gap) * ' + (1 - right) * share + ')');
    for (const ratio of row) {
      const tile = tiles[index++];
      const part = ratio / width;
      if (!stack) tile.style.setProperty('--column', 'calc(' + 100 * part + '% - var(--gap) * ' + (row.length - 1) * part + ')');
      line.append(tile);
    }
    book.append(line);
  }
}

function render() {
  if (!preview) return;
  byId('autoHelp').hidden = (themePreview?.style.theme ?? previewTemplate()?.style.theme ?? settings.theme) !== 'auto';
  const swatch = document.querySelector('.auto span').style;
  swatch.setProperty('--bg', automatic[0]);
  swatch.setProperty('--glass', automatic[1]);
  swatch.setProperty('--accent', automatic[2]);
  stylePreview(preview, previewLayout(), () => automatic);
  preview.querySelectorAll('.frame img').forEach(placeWatermark);
}

function stylePreview(doc, layout, palette) {
  const root = doc.documentElement.style;
  const style = { ...settings, ...previewTemplate()?.style, ...themePreview?.style };
  doc.querySelector('.ambient').dataset.background = style.background ?? 'ambient';
  doc.querySelector('.motion-toggle').hidden = style.background === 'still';
  const [heading, body] = presets[style.typography ?? 'modern'];
  const custom = typeof style.theme === 'object';
  const [bg, glass, accent, text] = custom ? displayPalette(style.theme) :
    style.theme === 'auto' ? palette() : themes[style.theme ?? 'classic'];
  const tinted = Boolean(style.theme && style.theme !== 'classic');
  const weight = family => {
    if (['Inter', 'Manrope', 'Source Sans 3', 'Nunito Sans'].includes(family)) return 200;
    if (family === 'DM Sans') return 100;
    if (['Space Grotesk', 'Cormorant Garamond'].includes(family)) return 300;
    return 400;
  };
  const family = name => {
    if (name === 'Inter') return '"Inter", "Geist", "Montserrat", system-ui, -apple-system, sans-serif';
    if (name === 'IBM Plex Mono') return '"IBM Plex Mono", ui-monospace, monospace';
    const serif = ['Cormorant Garamond', 'Playfair Display', 'Bodoni Moda', 'Libre Baskerville', 'Lora'];
    return '"' + name + '", ' + (serif.includes(name) ? 'Georgia, serif' : 'system-ui, -apple-system, sans-serif');
  };
  root.setProperty('--heading', family(heading));
  root.setProperty('--font', family(body));
  root.setProperty('--heading-weight', weight(heading));
  root.setProperty('--body-weight', Math.max(300, weight(body)));
  root.setProperty('--bg', bg);
  root.setProperty('--text', text ?? '');
  root.setProperty('--text-2', custom ? '#dadce5' : '');
  root.setProperty('--accent', tinted ? accent : '');
  root.setProperty('--glass-bg', tinted ? glass + '99' : '');
  root.setProperty('--header-bg', tinted ? glass + 'ed' : '');
  root.setProperty('--panel-bg', tinted ? glass + 'fa' : '');
  root.setProperty('--glow', tinted ? glass : '');
  for (const key of Object.keys(sizes)) {
    const property = '--' + key.replace(/[A-Z]/g, letter => '-' + letter.toLowerCase());
    root.setProperty(property, style[key] === undefined ? '' : style[key] + 'px');
  }
  const gap = { fauna: 8, people: 18 }[layout] ?? 12;
  doc.querySelector('#tiles').style.setProperty('--gap', (style.gallerySpacing ?? gap) + 'px');
  const mark = doc.querySelector('.brand__logo');
  mark.hidden = !logo && !byId('sampleLogo').checked;
  if (mark.hidden) mark.removeAttribute('src');
  else mark.src = logo?.src ?? 'assets/icon.png';
  const trial = !byId('style').hidden && byId('name').value.trim();
  doc.querySelector('.brand__name').textContent = trial || byId('siteName').value.trim() || 'Alex Rowan';
  const slogan = doc.querySelector('.brand__slogan');
  slogan.textContent = byId('siteSlogan').value.trim();
  slogan.hidden = !slogan.textContent;
}

function release(images) {
  for (const image of images) {
    if (image?.src?.startsWith('blob:')) URL.revokeObjectURL(image.src);
  }
}

function setWatermark(image) {
  release([watermark]);
  watermark = image;
  byId('useSample').hidden = !image;
  byId('watermarkLabel').textContent = image ? 'Preview my watermark' : 'Preview sample watermark';
}

function restoreSampleBranding() {
  ++revision.mark;
  ++revision.watermark;
  setWatermark();
  release([logo]);
  logo = undefined;
  byId('sampleLogo').checked = false;
  byId('sampleLogo').parentElement.hidden = false;
  byId('samples').hidden = true;
}

byId('name').oninput = render;
byId('sampleLogo').onchange = showImages;
byId('samples').onclick = () => {
  restoreSampleBranding();
  clearGalleryPreviews();
  selectGallery(activeGallery, true);
};
byId('showWatermark').onchange = render;
for (const id of ['showWatermark', 'watermarkPosition', 'watermarkSize', 'watermarkOpacity', 'protectOriginals']) {
  byId(id).addEventListener('change', revealWatermark);
}
byId('useSample').onclick = () => {
  ++revision.watermark;
  setWatermark();
  byId('showWatermark').checked = true;
  byId('showWatermark').focus();
  render();
  revealWatermark();
};

async function checkPng(file, still) {
  if (file.size > 4 * 1024 * 1024) throw new Error();
  const png = new DataView(await file.arrayBuffer());
  if (png.getUint32(0) !== 0x89504e47 || png.getUint32(4) !== 0x0d0a1a0a ||
      png.getUint32(16) > 4096 || png.getUint32(20) > 4096) throw new Error();
  if (!still) return;
  // A PNG animation must declare acTL before the first IDAT.
  for (let i = 8; i < png.byteLength; i += png.getUint32(i) + 12) {
    const type = png.getUint32(i + 4);
    if (type === 0x6163544c) throw new Error();
    if (type === 0x49444154) break;
  }
}

function hasInk(image) {
  const canvas = document.createElement('canvas');
  const w = canvas.width = image.naturalWidth;
  const h = canvas.height = image.naturalHeight;
  const ctx = canvas.getContext('2d');
  ctx.drawImage(image, 0, 0);
  const pixels = ctx.getImageData(0, 0, w, h).data;
  for (let i = 3; i < pixels.length; i += 4) {
    if (pixels[i]) return true;
  }
  return false;
}

// Keep a small still thumbnail for each row. Only the three visible preview
// tiles need to display the original blobs, even for a large selection.
function thumbnail(image, size) {
  const canvas = document.createElement('canvas');
  const scale = Math.min(1, size / Math.max(image.naturalWidth, image.naturalHeight));
  canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
  canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
  canvas.getContext('2d').drawImage(image, 0, 0, canvas.width, canvas.height);
  return canvas;
}

function serverFormat(name) {
  if (/\.hei[cf]$/i.test(name)) return 'HEIC or HEIF';
  if (/\.jxl$/i.test(name)) return 'JPEG XL';
}

function previewHelp(format) {
  return 'This browser could not preview the ' + format + ' selection. Darkroom can still convert supported stills on the server.';
}

class PreviewError extends Error {
  constructor(format) {
    super(previewHelp(format));
    this.format = format;
  }
}

async function decodePhoto(image, file) {
  try {
    await image.decode();
  } catch (error) {
    const format = serverFormat(file.name);
    throw format ? new PreviewError(format) : error;
  }
}

function localPhoto(file, image, size) {
  return {
    file, name: file.name, image: size ? thumbnail(image, size) : image,
    ratio: image.naturalWidth / image.naturalHeight, alt: 'Local preview photo',
  };
}

for (const [button, id] of [['photos', 'pictures'], ['logo', 'mark'], ['chooseWatermark', 'watermark']]) {
  byId(button).onclick = () => byId(id).click();
  byId(id).onchange = async event => {
    const files = [...event.target.files];
    event.target.value = '';
    if (!files.length) return;
    if (id === 'pictures') cancelFolder();
    const attempt = ++revision[id];
    const loaded = [];
    const isWatermark = id === 'watermark';
    const pngOnly = id !== 'pictures';
    const organising = !pngOnly && activeGallery;
    try {
      if (organising) {
        const names = files.map(file => file.name);
        if (!names.every(photoName) || new Set(names).size !== names.length) throw new Error();
      } else if (files.length > (pngOnly ? 1 : 3)) throw new Error();
      for (const file of files) {
        if (!byId(id).accept.split(',').includes(file.type) &&
            (pngOnly || !serverFormat(file.name))) throw new Error();
        if (pngOnly) await checkPng(file, isWatermark);
        const image = new Image();
        image.src = URL.createObjectURL(file);
        loaded.push(image);
        await decodePhoto(image, file);
        if (attempt !== revision[id]) return;
        if (pngOnly && image.naturalWidth * image.naturalHeight > 4194304) throw new Error();
        if (!pngOnly) {
          loaded[loaded.length - 1] = localPhoto(file, image, organising && 200);
          release([image]);
        }
      }
      if (isWatermark) {
        if (!hasInk(loaded[0])) throw new Error();
        setWatermark(loaded[0]);
        byId('showWatermark').checked = true;
      } else if (pngOnly) {
        release([logo]);
        logo = loaded[0];
        byId('sampleLogo').parentElement.hidden = true;
      } else {
        photos = loaded.splice(0);
        if (organising) previews.set(organising.id, {
          folder: previews.get(organising.id)?.folder,
          photos,
        });
        updatePalette();
      }
      loaded.length = 0;
      byId('samples').hidden = false;
      notice('');
      showImages();
      if (isWatermark) requestAnimationFrame(revealWatermark);
    } catch (error) {
      if (attempt === revision[id]) notice(isWatermark
        ? 'Choose a visible, still PNG watermark up to 4 MiB and 4096 pixels per side. The previous preview is unchanged.'
        : pngOnly
        ? 'Choose a smaller PNG logo, up to 4 MiB and 4096 pixels per side. A transparent square works well.'
        : error instanceof PreviewError
        ? error.message + ' The previous selection is unchanged.'
        : organising
        ? 'Choose photos with distinct, visible filenames this browser can open as JPEG, PNG, WebP, AVIF or GIF. The previous selection is unchanged.'
        : 'Choose one to three photos this browser can open as JPEG, PNG, WebP, AVIF or GIF.', true);
    } finally {
      release(loaded);
    }
  };
}

frame.onload = () => {
  preview = frame.contentDocument;
  showImages();
  notice('');
};
