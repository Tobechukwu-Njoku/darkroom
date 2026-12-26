'use strict';

const presets = {
  modern: ['Inter', 'Inter', 'Clean and understated'],
  editorial: ['Playfair Display', 'Source Sans 3', 'A bold magazine feel'],
  gallery: ['Cormorant Garamond', 'Inter', 'Fine, elegant lettering'],
  scandinavian: ['Manrope', 'Manrope', 'Light and geometric'],
  cinematic: ['Bodoni Moda', 'DM Sans', 'Dramatic contrast'],
  documentary: ['Libre Baskerville', 'Source Sans 3', 'Classic and readable'],
  analog: ['Space Grotesk', 'IBM Plex Mono', 'A technical, retro feel'],
  natural: ['Lora', 'Nunito Sans', 'Soft and organic'],
};

const themes = {
  classic: ['#060608', '#121218', '#f2f2f5'],
  ocean: ['#05111d', '#102637', '#a8ddff'],
  forest: ['#07130f', '#122b22', '#b3e6ca'],
  ember: ['#180d09', '#321e17', '#ffcca8'],
  auto: ['#060608', '#17171c', '#e0e0e5'],
};

// The last value is just the starting position for a slider. Never export
// a fixed pixel value until the photographer actually sets one.
const sizes = {
  gallerySpacing: ['Gallery spacing', 4, 32, 12],
  cornerRadius: ['Photo corners', 0, 32, 14],
  nameSize: ['Photographer name', 16, 36, 24],
  logoSize: ['Logo size', 24, 80, 48],
};

const byId = id => document.getElementById(id);
const title = text => text[0].toUpperCase() + text.slice(1);
const storageKey = 'darkroom.appearance.v1';
const maxBytes = 16 * 1024;
let settings = {};

function notice(message, error = false) {
  byId('notice').textContent = message;
  byId('notice').classList.toggle('error', error);
  if (message) window.scrollTo(0, 0);
}

// JSON.parse alone collapses duplicate keys and turns 16.0 or 16e0 into
// integers. Check the original tokens too, skipping quoted strings.
function validate(text) {
  const data = JSON.parse(text);
  if (!data || typeof data !== 'object' || Array.isArray(data)) throw new Error();
  const structure = text.replace(/"(?:[^"\\]|\\.)*"/gu, '""');
  if (structure.split(':').length - 1 !== Object.keys(data).length ||
      /[-.eE]/.test(structure)) throw new Error();
  for (const [key, value] of Object.entries(data)) {
    if (key === 'theme' || key === 'typography') {
      if (typeof value !== 'string') throw new Error();
      const name = value.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '');
      const options = key === 'theme' ? themes : presets;
      if (!/^[a-z]+$/i.test(name) || !Object.hasOwn(options, name.toLowerCase())) throw new Error();
      data[key] = name.toLowerCase();
    } else {
      if (!Object.hasOwn(sizes, key)) throw new Error();
      const [, min, max] = sizes[key];
      if (!Number.isInteger(value) || value < min || value > max) throw new Error();
    }
  }
  return data;
}

function updateStorage(action) {
  try {
    action(localStorage);
    byId('storage').textContent = 'Only appearance settings are remembered in this browser. Keep a downloaded copy.';
  } catch {
    byId('storage').textContent = 'Browser storage unavailable. Download your settings before closing this tab.';
  }
}

const type = byId('type');
const list = byId('presets');
const choices = Object.keys(presets);
let active = 0;
let prefix = '';
let previousKey = 0;

function describe(element, key) {
  const [heading, body, description] = presets[key];
  element.style.setProperty('--heading', '"' + heading + '"');
  element.style.setProperty('--font', '"' + body + '"');
  const label = document.createElement('strong');
  label.textContent = title(key);
  const detail = document.createElement('span');
  detail.textContent = description;
  const pair = document.createElement('span');
  pair.textContent = heading === body ? heading : heading + ' / ' + body;
  element.replaceChildren(label, detail, pair);
}

function highlight(index) {
  active = Math.max(0, Math.min(index, choices.length - 1));
  const option = list.children[active];
  type.setAttribute('aria-activedescendant', option.id);
  for (const child of list.children) child.classList.toggle('active', option === child);
  option.scrollIntoView({ block: 'nearest' });
}

function openList() {
  type.setAttribute('aria-expanded', 'true');
  list.hidden = false;
  if (list.getBoundingClientRect().bottom > innerHeight) {
    list.scrollIntoView({ block: 'end' });
  }
  highlight(choices.indexOf(settings.typography ?? 'modern'));
}

function closeList(commit) {
  list.hidden = true;
  type.setAttribute('aria-expanded', 'false');
  type.removeAttribute('aria-activedescendant');
  prefix = '';
  if (commit) {
    settings.typography = choices[active];
    refresh();
    save();
  }
}

for (const [index, key] of choices.entries()) {
  const option = document.createElement('div');
  option.id = 'preset-' + key;
  option.setAttribute('role', 'option');
  describe(option, key);
  option.onclick = () => {
    active = index;
    closeList(true);
    type.focus();
  };
  list.append(option);
}

type.onclick = () => list.hidden ? openList() : closeList(false);
document.addEventListener('pointerdown', event => {
  if (!list.hidden && !event.target.closest('.picker')) closeList(false);
});
type.onkeydown = event => {
  const { key } = event;
  if (event.ctrlKey || event.metaKey || event.altKey) return;
  if (key === 'Tab') {
    if (!list.hidden) closeList(true);
    return;
  }
  if (key === 'Escape') {
    closeList(false);
    return;
  }
  if (key === 'Enter' || key === ' ') {
    event.preventDefault();
    if (list.hidden) openList();
    else closeList(true);
    return;
  }
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(key) && !/^[a-z]$/i.test(key)) return;
  event.preventDefault();
  if (list.hidden) openList();
  const positions = { ArrowDown: active + 1, ArrowUp: active - 1, Home: 0, End: choices.length - 1 };
  if (Object.hasOwn(positions, key)) {
    prefix = '';
    highlight(positions[key]);
  } else {
    if (event.timeStamp - previousKey > 800) prefix = '';
    previousKey = event.timeStamp;
    prefix += key.toLowerCase();
    const match = choices.findIndex(choice => choice.startsWith(prefix));
    if (match >= 0) highlight(match);
  }
};

for (const [key, [bg, glass, accent]] of Object.entries(themes)) {
  const label = document.createElement('label');
  const input = document.createElement('input');
  input.type = 'radio';
  input.name = 'theme';
  input.value = key;
  input.onchange = () => {
    settings.theme = key;
    save();
  };
  const swatch = document.createElement('span');
  swatch.setAttribute('aria-hidden', 'true');
  swatch.style.cssText = `--bg:${bg};--glass:${glass};--accent:${accent}`;
  if (key === 'auto') {
    label.className = 'auto';
    input.setAttribute('aria-describedby', 'autoHelp');
  }
  label.append(input, swatch, key === 'auto' ? 'Auto · From the gallery cover' : title(key));
  byId('swatches').append(label);
}

function showSize(key) {
  const slider = byId(key);
  const value = settings[key];
  slider.value = value ?? sizes[key][3];
  const text = value === undefined ? 'Auto' : value + ' px';
  slider.setAttribute('aria-valuetext', text);
  byId(key + '-value').textContent = text;
  byId(key + '-default').disabled = value === undefined;
}

for (const [key, [label, min, max]] of Object.entries(sizes)) {
  const row = document.createElement('div');
  row.className = 'size';
  row.innerHTML = `<label for="${key}">${label}</label>
    <button id="${key}-default" aria-label="Default ${label.toLowerCase()}">Default</button>
    <input type="range" id="${key}" min="${min}" max="${max}">
    <output id="${key}-value" for="${key}"></output>`;
  byId('sizes').append(row);
  byId(key).oninput = event => {
    settings[key] = event.target.valueAsNumber;
    showSize(key);
    save();
  };
  byId(key + '-default').onclick = () => {
    delete settings[key];
    byId(key).focus();
    showSize(key);
    save();
  };
}

function refresh() {
  const key = settings.typography ?? 'modern';
  describe(type, key);
  for (const option of list.children) {
    option.setAttribute('aria-selected', option.id === 'preset-' + key);
  }
  for (const input of document.querySelectorAll('[name=theme]')) {
    input.checked = input.value === (settings.theme ?? 'classic');
  }
  for (const key of Object.keys(sizes)) showSize(key);
}

function save() {
  notice('');
  updateStorage(storage => storage.setItem(storageKey, JSON.stringify(settings)));
  render();
}

let importing = 0;
byId('import').onclick = () => byId('settings').click();
byId('settings').onchange = async event => {
  const file = event.target.files[0];
  event.target.value = '';
  if (!file) return;
  const attempt = ++importing;
  try {
    if (file.size > maxBytes) throw new Error();
    const bytes = await file.arrayBuffer();
    if (bytes.byteLength > maxBytes) throw new Error();
    const data = validate(new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes));
    if (attempt !== importing) return;
    settings = data;
    refresh();
    save();
    notice('Imported appearance settings. Preview images stay in this tab.');
  } catch {
    if (attempt === importing) notice('Could not import. Use a valid appearance.json up to 16 KiB with supported settings and whole pixel sizes. This editor cannot import protection or watermark settings. Your settings are unchanged.', true);
  }
};

byId('download').onclick = () => {
  const link = document.createElement('a');
  const file = new Blob([JSON.stringify(settings, null, 2) + '\n'], { type: 'application/json' });
  link.href = URL.createObjectURL(file);
  link.download = 'appearance.json';
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 30000);
  notice('This download omits protection and watermark settings. If you protect originals, keep PROTECT_ORIGINALS=true in the environment and restore your watermark settings before replacing appearance.json. Copy logo.png separately if needed and restart Darkroom.');
};

byId('reset').onclick = () => {
  ++importing;
  settings = {};
  byId('name').value = byId('name').defaultValue;
  updateStorage(storage => storage.removeItem(storageKey));
  refresh();
  restoreImages();
  notice('Editor reset to Darkroom defaults. Your site and downloaded files are unchanged.');
};

updateStorage(storage => {
  const saved = storage.getItem(storageKey);
  if (saved && saved.length <= maxBytes) {
    try { settings = validate(saved); }
    catch { storage.removeItem(storageKey); }
  }
});
refresh();
