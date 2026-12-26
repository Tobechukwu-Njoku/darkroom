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
  };
}
new ResizeObserver(fit).observe(stage);

const samples = [
  { src: 'customiser/shore.svg', ratio: 0.75, alt: 'Surf on a black sand beach' },
  { src: 'customiser/sunset.svg', ratio: 1.5, alt: 'Sea stacks at sunset' },
  { src: 'customiser/forest.svg', ratio: 1.5, alt: 'Mist among the firs' },
];
let photos = samples;
let logo;
const revision = { pictures: 0, mark: 0 };

// Match gallery_cover, then sample the same cell centres as photos/webp.rs.
// Browser decoding and scaling approximate the server's small WebP.
function coverPalette(images) {
  let cover = images[0];
  let best = Infinity;
  for (const image of images) {
    const ratio = image.naturalWidth / image.naturalHeight;
    const crop = Math.max(ratio / 1.5, 1.5 / ratio);
    if (ratio > 1 && crop < best) {
      best = crop;
      cover = image;
    }
  }
  const canvas = document.createElement('canvas');
  const scale = Math.min(1, 400 / cover.naturalWidth, 2400 / cover.naturalHeight);
  const w = canvas.width = Math.max(1, Math.round(cover.naturalWidth * scale));
  const h = canvas.height = Math.max(1, Math.round(cover.naturalHeight * scale));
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

function showImages() {
  if (!preview) return;
  const mark = preview.querySelector('.brand__logo');
  mark.hidden = !logo && !byId('sampleLogo').checked;
  if (mark.hidden) mark.removeAttribute('src');
  else mark.src = logo?.src ?? 'assets/icon.png';

  const book = preview.querySelector('.book');
  book.replaceChildren();
  const tiles = photos.map(({ src, ratio, alt }) => {
    const tile = preview.createElement('figure');
    tile.className = 'ph';
    tile.style.setProperty('--r', ratio);
    const container = preview.createElement('div');
    container.className = 'frame';
    const img = preview.createElement('img');
    img.alt = alt;
    img.src = src;
    container.append(img);
    tile.append(container);
    return tile;
  });

  // Match the three-photo Featured lead in templates/gallery/book.rs.
  // Keep unsuitable user photos full-width instead of cropping to fit.
  const [a, b, c] = photos.map(photo => photo.ratio);
  const right = 1 / (1 / b + 1 / c);
  const share = a / (a + right);
  const stack = share >= .37 && share <= .68 && right / b >= .29 && right / c >= .29 &&
    photos.every(photo => photo.ratio < 2.65);
  if (stack) {
    const line = preview.createElement('div');
    line.className = 'line stack';
    line.style.setProperty('--limit', Math.min(120, 82 * (a + right)) + 'svh');
    line.style.setProperty('--left', `calc(${100 * share}% - var(--gap) * ${(1 - right) * share})`);
    line.append(...tiles);
    book.append(line);
  } else {
    for (const [i, tile] of tiles.entries()) {
      const line = preview.createElement('div');
      line.className = 'line';
      line.style.setProperty('--limit', Math.min(120, 82 * photos[i].ratio) + 'svh');
      tile.style.setProperty('--column', '100%');
      line.append(tile);
      book.append(line);
    }
  }
  render();
}

function render() {
  if (!preview) return;
  const root = preview.documentElement.style;
  const [heading, body] = presets[settings.typography ?? 'modern'];
  const auto = settings.theme === 'auto';
  const [bg, glass, accent] = auto ? automatic : themes[settings.theme ?? 'classic'];
  const tinted = Boolean(settings.theme && settings.theme !== 'classic');
  byId('autoHelp').hidden = !auto;
  const swatch = document.querySelector('.auto span').style;
  swatch.setProperty('--bg', automatic[0]);
  swatch.setProperty('--glass', automatic[1]);
  swatch.setProperty('--accent', automatic[2]);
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
  root.setProperty('--accent', tinted ? accent : '');
  root.setProperty('--glass-bg', tinted ? glass + '99' : '');
  root.setProperty('--header-bg', tinted ? glass + 'ed' : '');
  root.setProperty('--panel-bg', tinted ? glass + 'fa' : '');
  root.setProperty('--glow', tinted ? glass : '');
  for (const key of Object.keys(sizes)) {
    const property = '--' + key.replace(/[A-Z]/g, letter => '-' + letter.toLowerCase());
    root.setProperty(property, settings[key] === undefined ? '' : settings[key] + 'px');
  }
  preview.querySelector('.book').style.setProperty('--gap', (settings.gallerySpacing ?? 12) + 'px');
  preview.querySelector('.brand__name').textContent = byId('name').value.trim() || byId('name').defaultValue;
}

function release(images) {
  for (const image of images) {
    if (image?.src.startsWith('blob:')) URL.revokeObjectURL(image.src);
  }
}

function restoreImages() {
  ++revision.pictures;
  ++revision.mark;
  release([...photos, logo]);
  photos = samples;
  automatic = sunset;
  logo = undefined;
  byId('sampleLogo').checked = false;
  byId('sampleLogo').parentElement.hidden = false;
  byId('samples').hidden = true;
  showImages();
}

byId('name').oninput = render;
byId('sampleLogo').onchange = showImages;
byId('samples').onclick = restoreImages;

for (const [button, id] of [['photos', 'pictures'], ['logo', 'mark']]) {
  byId(button).onclick = () => byId(id).click();
  byId(id).onchange = async event => {
    const files = [...event.target.files];
    event.target.value = '';
    if (!files.length) return;
    const attempt = ++revision[id];
    const loaded = [];
    const isLogo = id === 'mark';
    try {
      if (files.length > (isLogo ? 1 : 3)) throw new Error();
      for (const file of files) {
        if (!byId(id).accept.split(',').includes(file.type)) throw new Error();
        if (isLogo) {
          if (file.size > 4 * 1024 * 1024) throw new Error();
          const header = new DataView(await file.slice(0, 24).arrayBuffer());
          if (header.getUint32(0) !== 0x89504e47 || header.getUint32(4) !== 0x0d0a1a0a ||
              header.getUint32(16) > 4096 || header.getUint32(20) > 4096) throw new Error();
        }
        const image = new Image();
        image.src = URL.createObjectURL(file);
        loaded.push(image);
        await image.decode();
        if (attempt !== revision[id]) return;
        if (isLogo && image.naturalWidth * image.naturalHeight > 4194304) throw new Error();
      }
      if (isLogo) {
        release([logo]);
        logo = loaded[0];
        byId('sampleLogo').parentElement.hidden = true;
      } else {
        try { automatic = coverPalette(loaded); }
        catch { automatic = themes.auto; }
        release(photos);
        photos = loaded.map(image => ({
          src: image.src, ratio: image.naturalWidth / image.naturalHeight, alt: 'Local preview photo',
        }));
      }
      loaded.length = 0;
      byId('samples').hidden = false;
      notice('');
      showImages();
    } catch {
      if (attempt === revision[id]) notice(isLogo
        ? 'Choose a smaller PNG logo, up to 4 MiB and 4096 pixels per side. A transparent square works well.'
        : 'Choose one to three photos this browser can open as JPEG, PNG, WebP or AVIF.', true);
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
frame.srcdoc = '<!doctype html><html lang="en"><title>Featured</title>' +
  byId('portfolio').innerHTML + '</html>';
