'use strict';

// Keep in step with display_colour in appearance.rs. Never feed source CSS
// to the browser. Both appearance imports and ZIPs supply only #RRGGBB.
function displayColour(hex, light) {
  const channels = hex.slice(1).match(/../g).map(pair => parseInt(pair, 16));
  const [r, g, b] = channels.map(c => {
    const v = c / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  const y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return '#' + channels.map(c => {
    if (light && y < 0.48) c = 192 + Math.floor(c / 4);
    if (!light && y > 0.04) c = Math.floor(c / 5);
    return c.toString(16).padStart(2, '0');
  }).join('');
}

function displayPalette({ background, glass, accent, text }) {
  return [displayColour(background, false), displayColour(glass, false),
    displayColour(accent, true), displayColour(text, true)];
}

let themeAttempt = 0;
let themePreview;
let previousTheme;
const themeStatus = byId('themeStatus');
const chooseTheme = byId('chooseTheme');
const applyTheme = byId('applyTheme');
const undoTheme = byId('undoTheme');

function cancelThemePreview() {
  ++themeAttempt;
  if (byId('cancelTheme').hidden) return;
  themePreview = undefined;
  themeStatus.textContent = 'Showing current settings.';
  applyTheme.disabled = true;
  byId('cancelTheme').hidden = true;
  render();
}

function resetThemeImport() {
  cancelThemePreview();
  previousTheme = undefined;
  undoTheme.disabled = true;
  themeStatus.textContent = '';
  themeStatus.classList.remove('error');
}

function keepThemeEdit(key) {
  cancelThemePreview();
  if (previousTheme) delete previousTheme[key];
  undoTheme.disabled = !previousTheme || !Object.keys(previousTheme).length;
}

chooseTheme.onclick = () => byId('themeFile').click();
byId('cancelTheme').onclick = () => {
  cancelThemePreview();
  chooseTheme.focus();
};

byId('themeFile').onchange = async event => {
  const file = event.target.files[0];
  event.target.value = '';
  if (!file) return;
  if (previewTemplate()) cancelTemplate();
  cancelThemePreview();
  const attempt = ++themeAttempt;
  themeStatus.classList.remove('error');
  themeStatus.textContent = 'Reading theme locally…';
  byId('cancelTheme').hidden = false;
  try {
    const result = await readLinkStack(file);
    if (attempt !== themeAttempt) return;
    validateAppearance(result.style);
    const source = Object.values(result.style.theme);
    const adjusted = displayPalette(result.style.theme).some((c, i) => c !== source[i]);
    themeStatus.textContent = 'Preview only · ' + result.name + '. ' + result.description +
      ' Background, glass, accent and text · ' + source.join(' · ') + '.' +
      (adjusted ? ' Display colours adjusted for contrast.' : '') +
      ' Skipped PHP, Blade, scripts, fonts, images, links, HTML and other CSS.';
    themePreview = result;
    applyTheme.disabled = false;
    // The viewport may have changed while the file chooser was open.
    fit();
    render();
  } catch (error) {
    if (attempt !== themeAttempt) return;
    cancelThemePreview();
    themeStatus.classList.add('error');
    themeStatus.textContent = (error instanceof ThemeError ? error.message :
      'Cannot read this ZIP. Try the original download in a current browser.') + ' Settings unchanged.';
  }
};

applyTheme.onclick = () => {
  const { name, style } = themePreview;
  if (new Blob([JSON.stringify({ ...settings, ...style })]).size > maxBytes) {
    themeStatus.textContent = 'This theme would exceed the 16 KiB appearance limit. Shorten your settings first.';
    return;
  }
  previousTheme = { theme: settings.theme, background: settings.background };
  if (lastTemplate) delete lastTemplate.previous.theme;
  Object.assign(settings, style);
  cancelThemePreview();
  refreshStyle();
  save();
  undoTheme.disabled = false;
  themeStatus.textContent = name + ' applied. Undo keeps later manual choices.';
  undoTheme.focus();
};

undoTheme.onclick = () => {
  for (const [key, value] of Object.entries(previousTheme)) {
    if (value === undefined) delete settings[key];
    else settings[key] = value;
  }
  resetThemeImport();
  refreshStyle();
  save();
  themeStatus.textContent = 'Last theme undone.';
  chooseTheme.focus();
};
