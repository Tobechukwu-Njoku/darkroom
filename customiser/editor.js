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
const percentages = {
  watermarkSize: ['Watermark size', 5, 50, 20],
  watermarkOpacity: ['Opacity', 1, 100, 65],
};
const sliders = { ...sizes, ...percentages };
const position = byId('watermarkPosition');
const positions = Object.fromEntries([...position.options].map(option => [option.value, true]));
const background = byId('background');
const backgrounds = Object.fromEntries([...background.options].map(option => [option.value, option.text]));
const watermarkKeys = ['watermarkPosition', ...Object.keys(percentages), 'protectOriginals'];
const title = text => text[0].toUpperCase() + text.slice(1);
const maxBytes = 16 * 1024;
const textLabels = {
  caption: 'Title', description: 'Description', alt: 'Alt text for screen readers', copyright: 'Copyright',
};
// Exempt line feeds in place so separated surrogate halves never become a pair.
const validText = value => typeof value === 'string' && !/(?!\n)[\p{Cs}\p{Cc}]/u.test(value);
let settings = {};
const layouts = ['featured', 'fauna', 'people', 'landscape', 'urban', 'film'];
const reservedIds = ['about', 'contact', 'thanks', 'healthz', 'sitemap', 'images', 'api', 'assets'];

function galleryId(value) {
  return typeof value === 'string' && /^[a-zA-Z0-9_-]+$/.test(value) &&
    !reservedIds.includes(value);
}

function photoName(value) {
  return typeof value === 'string' && !value.startsWith('.') &&
    !/[/\\\p{Cc}\p{Cs}]/u.test(value) && /\.(jpe?g|png|webp|avif|heic|heif|jxl|gif)$/i.test(value);
}

function notice(message, error = false) {
  byId('notice').textContent = message;
  byId('notice').classList.toggle('error', error);
  if (message) window.scrollTo(0, 0);
}

// Return the number of validated keys, including nested objects, for the
// duplicate-key check on the original JSON (standalone or in a bundle).
function validateAppearance(data) {
  if (!data || typeof data !== 'object' || Array.isArray(data)) throw new Error();
  let fields = Object.keys(data).length;
  for (const [key, value] of Object.entries(data)) {
    if (key === 'photoText') {
      if (!Array.isArray(value)) throw new Error();
      const seen = new Set();
      for (const entry of value) {
        if (!galleryId(entry?.gallery) || !photoName(entry.file)) throw new Error();
        const id = entry.gallery + '/' + entry.file;
        const keys = Object.keys(entry).filter(k => k !== 'gallery' && k !== 'file');
        if (seen.has(id) || !keys.length ||
            keys.some(k => !Object.hasOwn(textLabels, k) || !validText(entry[k]))) throw new Error();
        seen.add(id);
        fields += keys.length + 2;
      }
    } else if (key === 'galleries') {
      if (!Array.isArray(value)) throw new Error();
      const seen = new Set();
      for (const gallery of value) {
        if (!galleryId(gallery?.id) || seen.has(gallery.id) ||
            Object.keys(gallery).some(k => !['id', 'layout', 'cover', 'photoOrder', 'focalPoints'].includes(k)) ||
            ('layout' in gallery && !layouts.includes(gallery.layout)) ||
            ('cover' in gallery && !photoName(gallery.cover))) throw new Error();
        const names = gallery.photoOrder;
        if (names !== undefined && (!Array.isArray(names) || !names.every(photoName) ||
            new Set(names).size !== names.length)) throw new Error();
        const points = gallery.focalPoints;
        if (points !== undefined) {
          if (!points || typeof points !== 'object' || Array.isArray(points)) throw new Error();
          for (const [name, pair] of Object.entries(points)) {
            if (!photoName(name) || !Array.isArray(pair) || pair.length !== 2 ||
                !pair.every(n => Number.isInteger(n) && n >= 0 && n <= 100)) throw new Error();
            fields++;
          }
        }
        fields += Object.keys(gallery).length;
        seen.add(gallery.id);
      }
    } else if (key === 'protectOriginals') {
      if (typeof value !== 'boolean' && value !== 'unmarked') throw new Error();
    } else if (key === 'useGalleryOrder') {
      if (typeof value !== 'boolean') throw new Error();
    } else if (key === 'theme' && typeof value === 'object') {
      requireFields(value, ['background', 'glass', 'accent', 'text']);
      for (const colour of Object.values(value)) {
        if (typeof colour !== 'string' || !/^#[0-9a-f]{6}$/i.test(colour)) throw new Error();
      }
      fields += 4;
    } else if (key === 'theme' || key === 'background' || key === 'typography' || key === 'watermarkPosition') {
      if (typeof value !== 'string') throw new Error();
      const name = value.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '');
      const options = { theme: themes, background: backgrounds, typography: presets, watermarkPosition: positions }[key];
      if (!/^[a-z-]+$/i.test(name) || !Object.hasOwn(options, name.toLowerCase())) throw new Error();
      data[key] = name.toLowerCase();
    } else {
      if (!Object.hasOwn(sliders, key)) throw new Error();
      const [, min, max] = sliders[key];
      if (!Number.isInteger(value) || value < min || value > max) throw new Error();
    }
  }
  return fields;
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
    refreshStyle();
    saveStyle('typography');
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

background.onchange = () => {
  settings.background = background.value;
  keepThemeEdit('background');
  save();
};

for (const [key, [bg, glass, accent]] of Object.entries(themes)) {
  const label = document.createElement('label');
  const input = document.createElement('input');
  input.type = 'radio';
  input.name = 'theme';
  input.value = key;
  input.onchange = () => {
    settings.theme = key;
    keepThemeEdit('theme');
    byId('customColours').hidden = true;
    saveStyle('theme');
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
  slider.value = value ?? sliders[key][3];
  const text = Object.hasOwn(percentages, key) ? slider.value + '%' :
    value === undefined ? 'Auto' : value + ' px';
  slider.setAttribute('aria-valuetext', text);
  byId(key + '-value').textContent = text;
  byId(key + '-default').disabled = value === undefined;
}

for (const [key, [label, min, max]] of Object.entries(sliders)) {
  const percent = Object.hasOwn(percentages, key);
  const row = document.createElement('div');
  row.className = 'size';
  row.innerHTML = `<label for="${key}">${label}</label>
    <button id="${key}-default" aria-label="Default ${label.toLowerCase()}">Default</button>
    <input type="range" id="${key}" min="${min}" max="${max}">
    <output id="${key}-value" for="${key}"></output>`;
  byId(percent ? 'percentages' : 'sizes').append(row);
  byId(key).oninput = event => {
    settings[key] = event.target.valueAsNumber;
    if (percent) byId('showWatermark').checked = true;
    showSize(key);
    saveStyle(key);
  };
  byId(key + '-default').onclick = () => {
    delete settings[key];
    byId(key).focus();
    showSize(key);
    saveStyle(key);
  };
}

position.onchange = () => {
  settings.watermarkPosition = position.value;
  byId('showWatermark').checked = true;
  save();
};

const exposure = 'Replacing appearance.json with an unprotected file can make originals public. Keep PROTECT_ORIGINALS=true (marked) or PROTECT_ORIGINALS=unmarked in the environment to prevent this.';
const protection = byId('protectOriginals');

function confirmProtection(next) {
  if (settings.protectOriginals && !next) {
    return confirm(exposure + '\n\nTurn off protection in the editor?');
  }
  if (settings.protectOriginals === true && next === 'unmarked') {
    return confirm('Remove the visible watermark from display copies? Originals will stay protected.');
  }
  return true;
}

protection.onchange = () => {
  const next = { true: true, false: false, unmarked: 'unmarked' }[protection.value];
  if (next === undefined || !confirmProtection(next)) {
    protection.value = String(settings.protectOriginals ?? false);
    return;
  }
  settings.protectOriginals = next;
  if (next) byId('showWatermark').checked = next === true;
  save();
};

function showPolicy() {
  if (!byId('export').hidden) reviewPhotoText();
  byId('downloadStatus').textContent = '';
  byId('bundleStatus').textContent = '';
  const unmarked = settings.protectOriginals === 'unmarked';
  byId('watermarkControls').hidden = unmarked;
  byId('policy').textContent = unmarked
    ? 'Protection on in this file. No visible watermark.'
    : settings.protectOriginals
    ? 'Protection on in this file. Install watermark.png separately.'
    : 'Protection off in this file.';
  byId('exportPolicy').textContent = byId('policy').textContent + (settings.protectOriginals
    ? ' Keep PROTECT_ORIGINALS=' + settings.protectOriginals + ' in the environment.'
    : ' Replacing a protected file can make originals public.');
  byId('summary').textContent = Object.keys(settings).length
    ? [title(settings.typography ?? 'modern'), typeof settings.theme === 'object' ? 'Custom palette' : title(settings.theme ?? 'classic'),
      backgrounds[settings.background ?? 'ambient'],
      'Galleries customised: ' + (settings.galleries?.length ?? 0)].join(' · ')
    : 'No appearance choices yet. This file would restore defaults.';
}

function refreshStyle() {
  background.value = settings.background ?? 'ambient';
  const custom = byId('customColours');
  custom.hidden = typeof settings.theme !== 'object';
  custom.textContent = custom.hidden ? '' : 'Custom palette · ' + Object.values(settings.theme).join(' · ');
  const key = settings.typography ?? 'modern';
  describe(type, key);
  for (const option of list.children) {
    option.setAttribute('aria-selected', option.id === 'preset-' + key);
  }
  for (const input of document.querySelectorAll('[name=theme]')) {
    input.checked = input.value === (settings.theme ?? 'classic');
  }
  for (const key of Object.keys(sliders)) showSize(key);
}

function refresh() {
  refreshStyle();
  position.value = settings.watermarkPosition ?? 'bottom-right';
  protection.value = String(settings.protectOriginals ?? false);
  byId('showWatermark').checked = settings.protectOriginals !== 'unmarked' &&
    watermarkKeys.some(key => Boolean(settings[key]));
  showPolicy();
}

function save() {
  notice('');
  showPolicy();
  render();
}

let importing = 0;
let failedImport = false;
function disableDownloads(disabled) {
  byId('openTranslations').disabled = byId('openDownloads').disabled = disabled;
  byId('download').disabled = byId('downloadBundle').disabled = disabled;
  byId('saveProfile').disabled = byId('backupProfiles').disabled = disabled;
  byId('savePrivateProfile').disabled = byId('completeBackup').disabled = disabled;
}

function cancelSettingsImport() {
  ++importing;
  disableDownloads(false);
}

// Clearing a value can leave native Undo pointing at the previous site,
// especially when the next value is also empty. Replace the control itself.
function freshTextField(field, value = '') {
  const next = field.cloneNode(false);
  next.value = value;
  next.oninput = field.oninput;
  next.onkeydown = field.onkeydown;
  field.replaceWith(next);
  return next;
}

function openSettings({ site, appearance }, name) {
  if (site) {
    resetDrafts();
    // A pending import may finish while another tool is open.
    for (const dialog of document.querySelectorAll('dialog[open]')) dialog.close();
    labelDraft(name);
    restoreSetup(site);
    restoreSampleBranding();
  }
  settings = appearance;
  resetThemeImport();
  resetTemplates();
  refresh();
  if (byId('export').hidden) reviewPhotoText();
  openOrganiser();
  save();
}

byId('import').onclick = () => byId('settings').click();
byId('settings').onchange = async event => {
  const file = event.target.files[0];
  event.target.value = '';
  if (!file) return;
  const attempt = ++importing;
  disableDownloads(true);
  try {
    if (file.size > backupLimit) throw new Error();
    const data = readSettings(await file.arrayBuffer());
    if (attempt !== importing) return;
    if (data.format === backupFormat) {
      reviewBackup(data, true);
      return;
    }
    const { site, appearance } = data;
    if (!confirmProtection(appearance.protectOriginals) ||
        (site ? !confirm('Replace all Studio settings, including site and gallery choices? This clears local previews.' + draftWarning()) :
          (profiles.size || draftWarning()) && !confirm('Replace appearance edits for this site? Site details, separate files and saved profiles stay unchanged.'))) {
      notice('Import cancelled. Your settings are unchanged.');
      return;
    }
    failedImport = false;
    openSettings(data);
    notice(site ? 'Imported Studio bundle. Review protection and gallery choices in Export before installing.' :
      'Imported appearance settings. Unraid values are unchanged.');
  } catch {
    if (attempt !== importing) return;
    failedImport = true;
    notice('Could not import. Use appearance.json up to 16 KiB, a Studio v1 bundle up to 18 KiB, a v1 profile backup up to 1 MiB or a v2 backup up to 8 MiB. Your settings are unchanged. Do not replace your site file with this earlier version.', true);
  } finally {
    if (attempt === importing) disableDownloads(false);
  }
};

function currentBundle() {
  if (publishing.value === 'builtins' && !selectedFolders().length) {
    notice('Choose at least one built-in gallery or keep current settings before saving a bundle.', true);
    return;
  }
  try {
    return studioBundle(siteDraft(), structuredClone(settings));
  } catch {
    notice('Check the public name, slogan, gallery choices and 16 KiB appearance limit before saving.', true);
  }
}

function downloadFile(file, filename) {
  const link = document.createElement('a');
  link.href = URL.createObjectURL(file);
  link.download = filename;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 30000);
}

function downloadSettings(bundle) {
  if (new Blob([JSON.stringify(settings)]).size > maxBytes) {
    notice('Your settings exceed 16 KiB. Shorten photo text or a photo order, reset some focal points or remove a gallery entry before downloading.', true);
    return;
  }
  const value = bundle ? currentBundle() : settings;
  if (!value) return;
  const limit = bundle ? bundleLimit : maxBytes;
  let file = new Blob([JSON.stringify(value, null, 2) + '\n'], { type: 'application/json' });
  if (file.size > limit) file = new Blob([JSON.stringify(value)], { type: 'application/json' });
  const warning = [
    failedImport && 'The last import failed. This download uses the settings in the editor instead.',
    !settings.protectOriginals && exposure,
  ].filter(Boolean).join('\n');
  if (warning && !confirm(warning + '\n\nDownload these settings?')) return;
  downloadFile(file, bundle ? 'darkroom-studio.json' : 'appearance.json');
  if (bundle) byId('bundleStatus').textContent = 'Reopen darkroom-studio.json with Import. Only install appearance.json.';
  else byId('downloadStatus').textContent = 'Check your downloads for appearance.json. Copy any Unraid values below before closing.';
}
byId('download').onclick = () => downloadSettings(false);
byId('downloadBundle').onclick = () => downloadSettings(true);

byId('reset').onclick = () => {
  if ((profiles.size || draftWarning()) &&
      !confirm('Reset this draft and discard unsaved edits? Saved profiles stay unchanged.' + draftWarning())) return;
  cancelSettingsImport();
  const protectedReset = settings.protectOriginals;
  const appearance = protectedReset
    ? Object.fromEntries(Object.entries(settings).filter(([key]) => watermarkKeys.includes(key)))
    : {};
  openSettings({ site: {}, appearance });
  notice(protectedReset
    ? 'Editor reset. Protection and watermark settings kept. Preview images cleared.'
    : 'Editor reset to Darkroom defaults. Your site and downloaded files are unchanged.');
};

refresh();
