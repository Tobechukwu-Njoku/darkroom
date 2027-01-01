'use strict';

// Site setup is separate from the appearance file. Never infer publication
// choices from the organiser, sample galleries or a previous download.
const publishing = byId('publishing');
const folders = layouts.map(id => {
  const label = document.createElement('label');
  label.className = 'sample';
  const input = document.createElement('input');
  input.type = 'checkbox';
  input.autocomplete = 'off';
  input.value = id;
  input.onchange = showImages;
  label.append(input, id);
  byId('folders').append(label);
  return input;
});

function selectedFolders() {
  return publishing.value === 'builtins'
    ? folders.filter(input => input.checked).map(input => input.value)
    : [];
}

function siteDraft() {
  return {
    name: byId('siteName').value.trim(),
    slogan: byId('siteSlogan').value.trim(),
    galleries: publishing.value === 'auto' ? 'auto' : selectedFolders().join(','),
  };
}

function showPublishing() {
  byId('discovery').hidden = publishing.value !== 'auto';
  byId('builtInChoices').hidden = publishing.value !== 'builtins';
}
publishing.onchange = () => {
  showPublishing();
  showImages();
};
byId('siteName').oninput = render;
byId('siteSlogan').oninput = render;

function showUnraid() {
  const output = byId('unraid');
  output.replaceChildren();
  function field(label, key, value) {
    if (!value) return;
    const caption = document.createElement('label');
    caption.htmlFor = key;
    caption.textContent = label + ' · ' + key;
    const input = document.createElement('input');
    input.type = 'text';
    input.autocomplete = 'off';
    input.readOnly = true;
    input.id = key;
    input.value = value;
    input.onfocus = input.onclick = () => input.select();
    output.append(caption, input);
  }
  const site = siteDraft();
  field('Var 01: Name', 'SITE_NAME', site.name);
  field('Var 02: Slogan', 'SITE_SLOGAN', site.slogan);
  field('Var 17: Galleries', 'GALLERIES', site.galleries);
  if (publishing.value === 'builtins' && !site.galleries) {
    const warning = document.createElement('p');
    warning.textContent = 'No gallery value to copy. Return to Galleries and choose at least one folder.';
    output.append(warning);
  }
  if (!output.childElementCount) output.textContent = 'No Unraid changes to copy.';
}

function restoreSetup({ name = '', slogan = '', galleries = '' }) {
  freshTextField(byId('siteName'), name);
  freshTextField(byId('siteSlogan'), slogan);
  freshTextField(byId('name'));
  publishing.value = galleries && galleries !== 'auto' ? 'builtins' : galleries;
  const selected = galleries.split(',');
  for (const folder of folders) folder.checked = selected.includes(folder.value);
  showPublishing();
  showUnraid();
}

const steps = [...byId('steps').querySelectorAll('button')];
let current = 0;
function goToStep(index) {
  cancelThemePreview();
  if (previewTemplate()) cancelTemplate();
  current = index;
  for (const [i, step] of steps.entries()) {
    const panel = byId(step.getAttribute('aria-controls'));
    panel.hidden = i !== index;
    if (panel.hidden) step.removeAttribute('aria-current');
    else step.setAttribute('aria-current', 'step');
  }
  byId('back').hidden = index === 0;
  const next = steps[index + 1];
  byId('next').hidden = !next;
  if (next) byId('next').textContent = 'Next · ' + next.textContent + ' →';
  else {
    showUnraid();
    reviewPhotoText();
  }
  byId('downloadStatus').textContent = '';
  byId('bundleStatus').textContent = '';
  render();
  document.querySelector('.group:not([hidden]) h2').focus({ preventScroll: true });
  byId('steps').scrollIntoView({ block: 'start' });
}

for (const [index, step] of steps.entries()) step.onclick = () => goToStep(index);
byId('back').onclick = () => goToStep(current - 1);
byId('next').onclick = () => goToStep(current + 1);
byId('goExport').onclick = () => goToStep(steps.length - 1);
byId('next').textContent = 'Next · ' + steps[1].textContent + ' →';
