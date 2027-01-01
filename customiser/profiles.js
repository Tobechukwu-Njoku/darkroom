'use strict';

// Each saved copy owns its bundle and both optional files. Never merge
// individual files by name or share editable objects with a snapshot.
let profiles = new Map();
const backupFormat = 'darkroom-profiles';
const legacyBackupLimit = 1024 * 1024;
const backupLimit = 8 * legacyBackupLimit;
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
  if (data.format !== backupFormat || ![1, 2].includes(data.version) || !Array.isArray(data.profiles) ||
      !data.profiles.length || data.profiles.length > maxProfiles) throw new Error();
  const seen = new Set();
  let fields = 3;
  for (const entry of data.profiles) {
    requireFields(entry, data.version === 1 ? ['name', 'bundle'] : ['name', 'bundle', 'content', 'downloads']);
    if (!validProfileName(entry.name) || seen.has(entry.name)) throw new Error();
    seen.add(entry.name);
    fields += 2 + validateBundle(entry.bundle);
    if (data.version === 2) {
      fields += 2;
      if (entry.content !== null) fields += contentEditor.validateBackupContent(entry.content);
      if (entry.downloads !== null) fields += downloadsEditor.validateRules(entry.downloads);
    }
  }
  return fields;
}

function privateFiles(entry) {
  return [entry.content && 'content.json', entry.downloads && 'downloads.json'].filter(Boolean).join(' + ');
}

function showProfiles(selected) {
  profileList.replaceChildren(...Array.from(profiles.values(), entry =>
    new Option(entry.name + (privateFiles(entry) ? ' · private files' : ''), entry.name)));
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

function unsavedSettings() {
  const saved = profiles.get(activeProfile);
  return Object.entries(siteDraft()).some(([key, value]) => value !== (saved?.bundle.site[key] ?? '')) ||
    JSON.stringify(settings) !== JSON.stringify(saved?.bundle.appearance ?? {});
}

function savedFile(key, draft) {
  return JSON.stringify(draft) === JSON.stringify(profiles.get(activeProfile)?.[key] ?? null);
}

function unsavedDraft() {
  return unsavedSettings() || !savedFile('content', contentEditor.draft) ||
    !savedFile('downloads', downloadsEditor.draft);
}

// Browsers can suppress this prompt. Keep the backup reminder visible too.
window.addEventListener('beforeunload', event => {
  // Each file editor also tracks separate download confirmations.
  if (!profiles.size || (!needsBackup && !unsavedSettings())) return;
  event.preventDefault();
  event.returnValue = true;
});

function completeBackup(entries) {
  return { format: backupFormat, version: 2, profiles: [...entries] };
}

// Check the combined list too. Never accept a merge that can't be exported.
function prepareProfiles(entries) {
  const next = new Map(profiles);
  for (const entry of entries) next.set(entry.name, { content: null, downloads: null, ...entry });
  if (next.size > maxProfiles || new Blob([JSON.stringify(completeBackup(next.values()))]).size > backupLimit) {
    notice('Up to 50 profiles and 8 MiB fit in one tab. Open another Studio tab for more.', true);
    return;
  }
  return next;
}

function storeProfiles(next, selected) {
  // A previous download can't confirm a newer set of saved profiles.
  confirmBackup.hidden = true;
  profiles = next;
  showProfiles(selected);
}

function replacementWarning(entry) {
  const previous = profiles.get(entry.name);
  if (!previous) return '';
  const before = previous.bundle.appearance.protectOriginals;
  const after = entry.bundle.appearance.protectOriginals;
  const files = privateFiles(previous);
  return (files ? '\nThis replaces the saved ' + files + '. Omitted files will be removed.' : '') +
    (before && !after ? '\nOriginals could become public.' :
      before === true && after === 'unmarked' ? '\nVisible watermark removed.' : '');
}

function changedSections(entry) {
  const previous = profiles.get(entry.name);
  if (!previous) return '';
  const sections = [
    ['site and gallery selection', previous.bundle.site, entry.bundle.site],
    ['appearance and photo settings', previous.bundle.appearance, entry.bundle.appearance],
    ['content.json', previous.content, entry.content ?? null],
    ['downloads.json', previous.downloads, entry.downloads ?? null],
  ];
  const changes = sections.filter(([, before, after]) => JSON.stringify(before) !== JSON.stringify(after));
  return changes.length ? '\nChanges to ' + changes.map(([label]) => label).join(', ') : '\nSame saved settings';
}

function saveProfile(includePrivate) {
  const name = profileName.value.trim().replace(/\s+/gu, ' ');
  if (!validProfileName(name)) {
    profileStatus.textContent = 'Enter a profile name using up to 60 characters.';
    profileName.focus();
    return;
  }
  const bundle = currentBundle();
  if (!bundle || (failedImport && !confirm('The last import failed. Save the settings in the editor instead?'))) return;
  const changeSite = name !== activeProfile && (activeProfile || profiles.has(name));
  const entry = { name, bundle, content: null, downloads: null };
  if (includePrivate) {
    if (changeSite) {
      profileStatus.textContent = 'Switch to that profile first, or start blank for a new site. Open its own private files there.';
      return;
    }
    if (!contentEditor.draft && !downloadsEditor.draft) {
      profileStatus.textContent = 'Open this site’s file in Translations or Downloads first.';
      return;
    }
    entry.content = structuredClone(contentEditor.draft);
    entry.downloads = structuredClone(downloadsEditor.draft);
    try {
      validateBackup(completeBackup([entry]));
    } catch {
      notice('Cannot save private files. Check the 1 MiB content and 64 KiB download limits. Use image paths and links without credentials.', true);
      return;
    }
  }
  const next = prepareProfiles([entry]);
  if (!next) return;
  if (changeSite && draftWarning() &&
      !confirm('Save under a different profile?' + draftWarning())) return;
  const action = profiles.has(name) ? 'Overwrite saved profile' : 'Save profile';
  const warning = includePrivate && (contentEditor.uncertain || downloadsEditor.uncertain)
    ? 'A private import did not finish. This saves only the current drafts.\n\n' : '';
  if ((profiles.has(name) || includePrivate) && !confirm(warning + action + ' “' + name + '” ' +
      (includePrivate ? 'with ' + privateFiles(entry) + '? Confirm these files belong to this site. They can include contact details and unpublished work.' :
        'without private files?') + replacementWarning(entry))) return;
  storeProfiles(next, name);
  if (changeSite) resetDrafts();
  needsBackup = true;
  notice('');
  labelDraft(name);
  profileStatus.textContent = 'Saved in this tab. ' + (includePrivate
    ? 'Includes ' + privateFiles(entry) + '. Download a complete backup before closing.'
    : 'Separate drafts are excluded. Back up before closing.');
}
byId('saveProfile').onclick = () => saveProfile(false);
byId('savePrivateProfile').onclick = () => saveProfile(true);

function switchProfile(name) {
  const next = name ? structuredClone(profiles.get(name)) : { bundle: { site: {}, appearance: {} } };
  const files = privateFiles(next);
  const action = name ? 'Switch to “' + name + '”' + (files ? ' and open ' + files : '') + '?' :
    'Start a blank site with protection off?';
  if (!confirm(action + ' Discard unsaved edits and clear all local previews?' + draftWarning()) ||
      !confirmProtection(next.bundle.appearance.protectOriginals)) return;
  cancelSettingsImport();
  failedImport = false;
  openSettings(next.bundle, name);
  if (next.content) contentEditor.reset(next.content);
  if (next.downloads) downloadsEditor.reset(next.downloads);
  profileStatus.textContent = name ? 'Opened the saved copy. Choose preview images again.' :
    'Blank site. Import its settings or start with the public details above.';
}
byId('newProfile').onclick = () => switchProfile('');
byId('switchProfile').onclick = () => switchProfile(profileList.value);

function downloadProfiles(data) {
  const legacy = data.version === 1;
  const filename = legacy ? 'darkroom-profiles.json' : 'darkroom-backup.json';
  const omitted = legacy && [...profiles.values()].some(privateFiles);
  downloadFile(new Blob([JSON.stringify(data)], { type: 'application/json' }), filename);
  // A browser may still ask where to save, or cancel the download.
  confirmBackup.hidden = !needsBackup || omitted;
  profileStatus.textContent = 'Check your downloads for ' + filename + '. Keep it private.' +
    (omitted ? ' Saved private files were left out. Download a complete backup to keep them.' : '') +
    (!confirmBackup.hidden ? ' Confirm once the file is saved to dismiss the backup reminder.' : '') +
    (unsavedDraft() ? ' Unsaved changes in the editor were left out.' : '');
}

// Explicit allowlist for the settings-only export, even after a v2 restore.
byId('backupProfiles').onclick = () => downloadProfiles({ format: backupFormat, version: 1,
  profiles: Array.from(profiles.values(), ({ name, bundle }) => ({ name, bundle })) });
byId('completeBackup').onclick = () => reviewBackup(completeBackup(profiles.values()), false);

function reviewBackup(data, restore) {
  const next = restore && prepareProfiles(data.profiles);
  if (restore && !next) return;
  const dialog = byId('backupReview');
  const apply = byId('applyBackup');
  const heading = byId('backupTitle');
  const list = byId('backupEntries');
  heading.textContent = (restore ? 'Restore saved profiles' : 'Complete backup') + ' · v' + data.version;
  byId('backupScope').textContent = restore
    ? 'Replace matching profiles in full. Other saved sites and open edits stay unchanged. Switch to a restored profile to open its files.'
    : 'Only saved copies are included.' + (unsavedDraft() ? ' Unsaved changes in the editor will be left out.' : '');
  list.replaceChildren(...data.profiles.map(entry => {
    const { name, bundle: { appearance, site }, content, downloads } = entry;
    const item = document.createElement('li');
    const label = document.createElement('strong');
    label.textContent = (restore ? (profiles.has(name) ? 'Replace ' : 'Add ') : '') + name;
    const originals = downloads?.some(rule => rule.default === 'original' ||
      rule.photos?.some(photo => photo.mode === 'original'));
    const protection = appearance.protectOriginals;
    item.append(label, '\n' + (site.name || 'No site name') + ' · Galleries ' + (site.galleries || 'unchanged') +
      ' · ' + (appearance.galleries?.length ?? 0) + ' customised' +
      '\nOriginal protection ' + (protection === true ? 'marked' : protection || 'off') +
      '\n' + (content ? 'content.json · ' + Object.keys(content.translations ?? {}).length + ' translations' : 'No content.json') +
      '\n' + (downloads ? 'downloads.json · ' + downloads.length + ' galleries' : 'No downloads.json') +
      (originals ? '\nOriginal downloads can expose metadata.' : '') +
      (restore ? changedSections(entry) + replacementWarning(entry) : ''));
    return item;
  }));
  apply.textContent = restore ? 'Restore profiles' : 'Download complete backup';
  byId('cancelBackup').onclick = () => dialog.close();
  dialog.onclose = () => {
    if (dialog.open) return;
    apply.onclick = null;
    list.replaceChildren();
  };
  apply.onclick = () => {
    dialog.close();
    if (!restore) return downloadProfiles(data);
    // The open draft still belongs to the old copy. Don't associate its
    // private files with a newly restored site sharing the same name.
    if (data.profiles.some(entry => entry.name === activeProfile)) labelDraft();
    storeProfiles(next, data.profiles[0].name);
    profileStatus.textContent = '';
    byId('profiles').open = true;
    notice('Profiles restored. Your editor is unchanged. Open Site and switch to a saved profile.');
  };
  dialog.showModal();
  heading.focus();
  dialog.scrollTop = 0;
}

confirmBackup.onclick = () => {
  needsBackup = false;
  confirmBackup.hidden = true;
  profileStatus.textContent = 'Backup confirmed.' +
    (unsavedDraft() ? ' Unsaved changes in the editor were left out.' : '');
  byId('backupProfiles').focus();
};
