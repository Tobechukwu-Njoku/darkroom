'use strict';

const templates = {
  'Still waters': {
    style: { typography: 'gallery', theme: 'ocean', gallerySpacing: 28, cornerRadius: 0 },
    layout: 'landscape',
  },
  'Field notes': {
    style: { typography: 'natural', theme: 'forest', gallerySpacing: 14, cornerRadius: 16 },
    layout: 'fauna',
  },
  'After hours': {
    style: { typography: 'analog', theme: 'ember', gallerySpacing: 6, cornerRadius: 4 },
    layout: 'urban',
  },
};

const templatePicker = byId('template');
const templateStatus = byId('templateStatus');
const applyTemplate = byId('applyTemplate');
const undoTemplate = byId('undoTemplate');
for (const name of Object.keys(templates)) templatePicker.add(new Option(name, name));

// Only layouts assigned here can follow a second template. Imported layouts
// and manual choices belong to the photographer, even if the values match.
const assignedLayouts = new WeakSet();
let lastTemplate;
let styleRevision = 0;

// Each tool keeps one undo record. A shared key (the palette) belongs to
// the newer change until that change is undone. Undoing the older change
// first moves its original value into the newer record instead.
function rememberStyle(style, replaced, other) {
  // The replaced application now stays in effect. An older undo must
  // leave its palette alone. An intervening newer undo still needs it.
  if (replaced && other && replaced.revision > other.revision) {
    delete other.previous.theme;
  }
  const previous = {};
  for (const key of Object.keys(style)) previous[key] = settings[key];
  return { revision: ++styleRevision, previous };
}

function restoreStyle(change, other) {
  for (const [key, value] of Object.entries(change.previous)) {
    if (other?.revision > change.revision && Object.hasOwn(other.previous, key)) {
      other.previous[key] = value;
    } else if (value === undefined) delete settings[key];
    else settings[key] = value;
  }
}

function acceptsLayout(gallery) {
  return !gallery.layout || assignedLayouts.has(gallery);
}
byId('layout').addEventListener('change', () => {
  assignedLayouts.delete(activeGallery);
  lastTemplate?.layouts.delete(activeGallery);
});

function previewTemplate() {
  return templates[templatePicker.value];
}

function resetTemplates() {
  lastTemplate = undefined;
  undoTemplate.disabled = true;
  templatePicker.value = '';
  applyTemplate.disabled = true;
  templateStatus.textContent = 'Choose a look to preview it before applying.';
}
resetTemplates();

function cancelTemplate() {
  templatePicker.value = '';
  applyTemplate.disabled = true;
  templateStatus.textContent = 'Showing current settings.';
  showImages();
}

function saveStyle(key) {
  // A manual choice wins even if it matches the template value.
  if (lastTemplate) delete lastTemplate.previous[key];
  if (previewTemplate()) cancelTemplate();
  save();
}

templatePicker.onchange = () => {
  cancelThemePreview();
  const look = previewTemplate();
  if (!look) return cancelTemplate();
  const { typography, theme, gallerySpacing, cornerRadius } = look.style;
  const count = settings.galleries?.filter(acceptsLayout).length ?? 0;
  const scope = count ? title(look.layout) + ' layout for ' + count +
    (count === 1 ? ' gallery.' : ' galleries.') :
    'No layout changes. Add a gallery with Site default to try ' + title(look.layout) + '.';
  templateStatus.textContent = 'Preview only · ' + title(typography) + ' · ' + title(theme) +
    ' · ' + gallerySpacing + ' px spacing · ' + cornerRadius + ' px corners. ' + scope;
  applyTemplate.disabled = false;
  showImages();
};

function finishTemplate(message) {
  notice('');
  refreshStyle();
  if (activeGallery) byId('layout').value = activeGallery.layout ?? '';
  undoTemplate.disabled = !lastTemplate;
  cancelTemplate();
  showPolicy();
  templateStatus.textContent = message;
  templatePicker.focus();
}

applyTemplate.onclick = () => {
  cancelThemePreview();
  const { style, layout } = previewTemplate();
  lastTemplate = { ...rememberStyle(style, lastTemplate, lastTheme), layouts: new Map() };
  updateThemeUndo();
  Object.assign(settings, style);
  for (const gallery of settings.galleries ?? []) {
    if (!acceptsLayout(gallery)) continue;
    lastTemplate.layouts.set(gallery, gallery.layout);
    assignedLayouts.add(gallery);
    gallery.layout = layout;
  }
  finishTemplate(templatePicker.value + ' applied. You can fine-tune the settings below.');
};

undoTemplate.onclick = () => {
  cancelThemePreview();
  // Keep later edits and the organiser's references to local photos intact.
  restoreStyle(lastTemplate, lastTheme);
  for (const [gallery, layout] of lastTemplate.layouts) {
    if (layout === undefined) {
      delete gallery.layout;
      assignedLayouts.delete(gallery);
    } else gallery.layout = layout;
  }
  // The template layout may have been a preview gallery's last saved choice.
  if (lastTemplate.layouts.size) syncGallerySettings();
  resetTemplates();
  finishTemplate('Last template undone.');
};
