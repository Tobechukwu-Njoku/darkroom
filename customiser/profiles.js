'use strict';

// Only validated bundle snapshots live here. The organiser edits nested
// objects in place, so never share a gallery or caption with the draft.
const profiles = new Map();
const backupFormat = 'darkroom-profiles';
const backupLimit = 1024 * 1024;
const maxProfiles = 50;
let profileName = byId('profileName');
const profileList = byId('profileList');
const profileStatus = byId('profileStatus');
const confirmBackup = byId('confirmBackup');
let activeProfile = '';
let needsBackup = false;

function validProfileName(name) {
  return validText(name) && name.length > 0 && name.length <= profileName.maxLength &&
    name === name.trim().replace(/\s+/gu, ' ') && !/\p{Bidi_Control}/u.test(name);
}

function validateBackup(data) {
  requireFields(data, ['format', 'version', 'profiles']);
  if (data.format !== backupFormat || data.version !== 1 || !Array.isArray(data.profiles) ||
      !data.profiles.length || data.profiles.length > maxProfiles) throw new Error();
  const seen = new Set();
  let fields = 3;
  for (const entry of data.profiles) {
    requireFields(entry, ['name', 'bundle']);
    if (!validProfileName(entry.name) || seen.has(entry.name)) throw new Error();
    seen.add(entry.name);
    fields += 2 + validateBundle(entry.bundle);
  }
  return fields;
}

function showProfiles(selected) {
  profileList.replaceChildren(...Array.from(profiles.keys(), name => new Option(name, name)));
  profileList.value = selected;
  byId('savedProfiles').hidden = false;
}

function labelDraft(name = '') {
  activeProfile = name;
  profileName = freshTextField(profileName, name);
  const label = byId('currentProfile');
  label.hidden = !name;
  label.textContent = name ? 'Editing ' + name + ' · Save changes in Site' : '';
  profileStatus.textContent = '';
}

function unsavedDraft() {
  const saved = profiles.get(activeProfile);
  return Object.entries(siteDraft()).some(([key, value]) => value !== (saved?.site[key] ?? '')) ||
    JSON.stringify(settings) !== JSON.stringify(saved?.appearance ?? {});
}

// Browsers can suppress this prompt. Keep the backup reminder visible too.
window.addEventListener('beforeunload', event => {
  if (!profiles.size || (!needsBackup && !unsavedDraft())) return;
  event.preventDefault();
  event.returnValue = true;
});

// A backup restores the list only. Keep the open draft and unrelated
// profiles intact, and ask once before replacing any saved copies.
function storeProfiles(entries) {
  const replaced = entries.filter(({ name }) => profiles.has(name));
  if (profiles.size + entries.length - replaced.length > maxProfiles) {
    notice('Up to 50 profiles fit in one tab. Open another Studio tab for more.', true);
    return false;
  }
  if (replaced.length) {
    const warnings = replaced.map(({ name, bundle }) => {
      const before = profiles.get(name).appearance.protectOriginals;
      const after = bundle.appearance.protectOriginals;
      return name + (before && !after ? ' — originals could become public' :
        before === true && after === 'unmarked' ? ' — visible watermark removed' : '');
    });
    if (!confirm('Overwrite these saved profiles in this tab?\n\n' + warnings.join('\n'))) return false;
  }
  // A previous download can't confirm a newer set of saved profiles.
  confirmBackup.hidden = true;
  for (const { name, bundle } of entries) profiles.set(name, bundle);
  showProfiles(entries[0].name);
  return true;
}

function restoreProfiles(entries) {
  if (!storeProfiles(entries)) return;
  profileStatus.textContent = '';
  byId('profiles').open = true;
  notice('Profiles restored. Your editor is unchanged. Open Site and switch to a saved profile.');
}

byId('saveProfile').onclick = () => {
  const name = profileName.value.trim().replace(/\s+/gu, ' ');
  if (!validProfileName(name)) {
    profileStatus.textContent = 'Enter a profile name using up to 60 characters.';
    profileName.focus();
    return;
  }
  const bundle = currentBundle();
  if (!bundle || (failedImport && !confirm('The last import failed. Save the settings in the editor instead?'))) return;
  const changeSite = name !== activeProfile && (activeProfile || profiles.has(name));
  if (changeSite && contentEditor.warning() &&
      !confirm('Save under a different profile?' + contentEditor.warning())) return;
  if (!storeProfiles([{ name, bundle }])) return;
  if (changeSite) contentEditor.reset();
  needsBackup = true;
  notice('');
  labelDraft(name);
  profileStatus.textContent = 'Saved in this tab. Back up all profiles before closing.';
};

function switchProfile(name) {
  const next = name ? structuredClone(profiles.get(name)) : { site: {}, appearance: {} };
  const action = name ? 'Switch to “' + name + '”?' : 'Start a blank site with protection off?';
  if (!confirm(action + ' Discard unsaved edits and clear all local previews?' + contentEditor.warning()) ||
      !confirmProtection(next.appearance.protectOriginals)) return;
  cancelSettingsImport();
  failedImport = false;
  openSettings(next, name);
  profileStatus.textContent = name ? 'Opened the saved copy. Choose preview images again.' :
    'Blank site. Import its settings or start with the public details above.';
}
byId('newProfile').onclick = () => switchProfile('');
byId('switchProfile').onclick = () => switchProfile(profileList.value);

byId('backupProfiles').onclick = () => {
  // Even 50 maximum-size compact bundles and names fit within 1 MiB.
  const data = { format: backupFormat, version: 1,
    profiles: Array.from(profiles, ([name, bundle]) => ({ name, bundle })) };
  downloadFile(new Blob([JSON.stringify(data)], { type: 'application/json' }), 'darkroom-profiles.json');
  // A browser may still ask where to save, or cancel the download.
  confirmBackup.hidden = !needsBackup;
  profileStatus.textContent = 'Check your downloads for darkroom-profiles.json. Keep it private.' +
    (needsBackup ? ' Confirm once the file is saved to dismiss the backup reminder.' : '') +
    (unsavedDraft() ? ' Unsaved changes in the editor were left out.' : '');
};

confirmBackup.onclick = () => {
  needsBackup = false;
  confirmBackup.hidden = true;
  profileStatus.textContent = 'Backup confirmed.' +
    (unsavedDraft() ? ' Unsaved changes in the editor were left out.' : '');
  byId('backupProfiles').focus();
};
