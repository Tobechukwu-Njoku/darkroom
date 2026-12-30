'use strict';

// Mirror photos/galleries.rs. The URL depends on the original UTF-8 bytes,
// never the display label, locale, other folders or order of arrival.
function eligibleFolder(name) {
  const trimmed = name.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '');
  const lower = trimmed.replace(/[A-Z]/g, letter => letter.toLowerCase());
  return !/^[._@#$]/.test(trimmed) && /[\p{Alphabetic}\p{N}]/u.test(name) &&
    !/[/\\\p{Cc}\p{Cs}\uFFFD]/u.test(name) && !reservedIds.includes(lower) &&
    !['photo', 'index.html', 'sitemap.xml', 'robots.txt', 'favicon.ico', 'favicon.png',
      'system volume information', 'lost+found', 'thumbnails', 'recycle bin'].includes(lower);
}

async function automaticId(name) {
  const words = name.match(/[a-zA-Z0-9]+/g) ?? [];
  const slug = words.join('-');
  if (name === words.join(' ') && slug.length <= 80) return slug;
  const hash = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(name));
  const suffix = Array.from(new Uint8Array(hash, 0, 8), byte => byte.toString(16).padStart(2, '0'));
  return (slug || 'gallery').slice(0, 60) + '--' + suffix.join('');
}

const numeric = new Intl.Collator('en', { numeric: true });
function naturalOrder(a, b) {
  return numeric.compare(a, b) || (a < b ? -1 : a > b ? 1 : 0);
}

function folderOrder(a, b) {
  const rank = name => layouts.includes(name) ? layouts.indexOf(name) : layouts.length;
  return rank(a) - rank(b) || naturalOrder(a, b);
}

// Directory readers can return many batches. Only visit the two levels we
// need, and never flatten files from a deeper directory into a gallery.
async function* children(directory, signal) {
  const reader = directory.createReader();
  while (!signal.aborted) {
    const batch = await new Promise((resolve, reject) => reader.readEntries(resolve, reject));
    if (!batch.length) return;
    yield* batch;
  }
}

async function droppedFolder(root, add, signal) {
  if (!root?.isDirectory) throw new Error();
  for await (const dir of children(root, signal)) {
    if (!dir.isDirectory || !eligibleFolder(dir.name)) continue;
    for await (const entry of children(dir, signal)) {
      if (entry.isFile) add(dir.name, entry.name,
        () => new Promise((resolve, reject) => entry.file(resolve, reject)));
    }
  }
}

function pickedFolder(files, add) {
  let root;
  for (const file of files) {
    const parts = file.webkitRelativePath.split('/');
    root ??= parts[0];
    if (!root || root !== parts[0] || parts.at(-1) !== file.name) throw new Error();
    if (parts.length === 3 && eligibleFolder(parts[1])) add(parts[1], file.name, () => file);
  }
}

const folderStatus = byId('folderStatus');
const cancelImport = byId('cancelFolder');
const folderPicker = byId('photoFolder');
const folderButton = byId('chooseFolder');
const drop = byId('folderDrop');
let scanning;

function cancelFolder() {
  scanning?.abort();
  scanning = undefined;
  cancelImport.hidden = true;
  folderStatus.textContent = '';
}

cancelImport.onclick = () => {
  cancelFolder();
  if (!folderButton.hidden) folderButton.focus();
  folderStatus.textContent = 'Cancelled. Your previews are unchanged.';
};

// Decode serially. Retain only the File and a small still, never the source
// image or a URL for every photo in every gallery.
async function readPhoto(read, name, signal) {
  const file = await read();
  if (signal.aborted || file.name !== name ||
      (file.type && !serverFormat(name) && !byId('pictures').accept.split(',').includes(file.type))) return;
  const image = new Image();
  image.src = URL.createObjectURL(file);
  try {
    await decodePhoto(image, file);
    if (!signal.aborted) return localPhoto(file, image, 128);
  } finally {
    URL.revokeObjectURL(image.src);
  }
}

async function scanFolder(collect) {
  cancelFolder();
  scanning = new AbortController();
  const { signal } = scanning;
  folderStatus.textContent = 'Looking for galleries…';
  cancelImport.hidden = false;
  const groups = new Map();
  const unsupported = new Set();
  let total = 0;
  let problem = 'Could not read one Photos folder. Try the picker or add gallery links below.';
  try {
    await collect((folder, name, read) => {
      // Recognise common source formats without reading them or retaining paths.
      const type = name.match(/^[^.].*\.(tiff?|bmp|jp2|jpe|jfif|ps[db]|raw|dng|arw|cr[23w]|nef|nrw|raf|orf|rw2|pef|srw|x3f)$/i);
      if (type) unsupported.add(type[1].toUpperCase());
      if (!photoName(name) || name.includes('\uFFFD')) return;
      if (++total > 2500) {
        problem = 'Over 2,500 candidate photos. Choose a smaller set or add individual galleries below.';
        throw new Error();
      }
      if (!groups.has(folder)) groups.set(folder, new Map());
      const files = groups.get(folder);
      if (files.has(name)) throw new Error();
      files.set(name, read);
    }, signal);

    const found = new Map();
    const ids = new Set();
    let checked = 0;
    let count = 0;
    let uncertain = false;
    const skippedFormats = new Set();
    for (const folder of [...groups.keys()].sort(folderOrder)) {
      if (signal.aborted) return;
      let id;
      try {
        id = await automaticId(folder);
      } catch {
        // No Web Crypto on some file: origins. Never substitute a plain slug.
        uncertain = true;
        continue;
      }
      if (ids.has(id)) {
        found.delete(id);
        uncertain = true;
        continue;
      }
      ids.add(id);
      const files = groups.get(folder);
      const album = [];
      for (const name of [...files.keys()].sort(naturalOrder)) {
        if (signal.aborted) return;
        if (checked++ % 25 === 0) folderStatus.textContent = 'Checking photo ' + checked + ' of ' + total + '…';
        try {
          const photo = await readPhoto(files.get(name), name, signal);
          if (photo) album.push(photo);
        } catch (error) {
          // A corrupt or unreadable file need not exclude its neighbours.
          if (error instanceof PreviewError) skippedFormats.add(error.format);
        }
      }
      if (album.length) found.set(id, { folder, photos: album });
    }
    if (signal.aborted) return;
    const help = (unsupported.size ? ' Unsupported formats skipped: ' + [...unsupported].sort().join(', ') + '.' : '') +
      (skippedFormats.size ? ' ' + previewHelp([...skippedFormats].join(', ')) : '') +
      (uncertain ? ' Some IDs could not be verified. Add their site map links below.' : '');
    if (!found.size) {
      folderStatus.textContent = 'No readable photos directly inside gallery folders. Previews unchanged. Check the file format and browser support.' + help;
      return;
    }
    for (const album of found.values()) count += album.photos.length;
    showFolder(found);
    folderStatus.textContent = 'Local galleries: ' + found.size + ' · Photos: ' + count + '.' +
      (count < total ? ' Some files were skipped. Check for damaged or unsupported images.' : '') + help;
  } catch {
    if (!signal.aborted) folderStatus.textContent = problem + ' Previews unchanged.';
  } finally {
    if (!signal.aborted) {
      scanning = undefined;
      cancelImport.hidden = true;
    }
  }
}

if ('webkitdirectory' in folderPicker) {
  folderButton.hidden = false;
  folderButton.onclick = () => folderPicker.click();
  folderPicker.onchange = () => {
    const files = [...folderPicker.files];
    folderPicker.value = '';
    scanFolder(add => pickedFolder(files, add));
  };
}

// Don't navigate away from unsaved edits if a file misses the drop area.
for (const type of ['dragover', 'drop']) {
  window.addEventListener(type, event => {
    if (event.dataTransfer.types.includes('Files')) event.preventDefault();
  });
}
drop.ondragover = event => event.preventDefault();
drop.ondrop = event => {
  event.preventDefault();
  const items = event.dataTransfer.items;
  // Capture the entry synchronously, before the drop event becomes protected.
  const root = items?.length === 1 && items[0].webkitGetAsEntry?.();
  scanFolder((add, signal) => droppedFolder(root, add, signal));
};
