'use strict';

// A deliberately small ZIP subset for LinkStack releases. Never materialise
// a directory tree or open a member by a name supplied by the UI.
class ThemeError extends Error {}

function requireTheme(condition, message = 'Malformed or unsupported ZIP structure.') {
  if (!condition) throw new ThemeError(message);
}

function themeDirectory(bytes) {
  const view = new DataView(bytes.buffer);
  const word = i => view.getUint16(i, true);
  const long = i => view.getUint32(i, true);
  const decode = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
  const entries = new Map();
  // Allow common timestamp and Unix ownership metadata only. In particular,
  // a Unicode path extra field must never give a member a second name.
  function checkExtra(start, length) {
    const end = start + length;
    requireTheme(end <= bytes.length);
    while (start < end) {
      requireTheme(start + 4 <= end && [0x5455, 0x7875, 0x000a].includes(word(start)),
        'Unsupported ZIP metadata. Try the original download.');
      start += 4 + word(start + 2);
    }
    requireTheme(start === end);
  }
  // GitHub adds the commit ID as a ZIP comment.
  let end = bytes.length - 22;
  if (end >= 40 && long(end - 40) === 0x06054b50 && word(end - 20) === 40 &&
      /^[0-9a-f]{40}$/i.test(decode.decode(bytes.subarray(end - 18)))) end -= 40;
  requireTheme(end >= 0 && long(end) === 0x06054b50 && end + 22 + word(end + 20) === bytes.length);
  const count = word(end + 10);
  requireTheme(count > 0 && count <= 128, 'Choose a theme with 1–128 ZIP entries.');
  const directory = long(end + 16);
  requireTheme(long(end + 4) === 0 && word(end + 8) === count && directory + long(end + 12) === end);

  let cursor = directory;
  let local = 0;
  let total = 0;
  for (let i = 0; i < count; i++) {
    requireTheme(cursor + 46 <= end && long(cursor) === 0x02014b50 && word(cursor + 34) === 0);
    const flags = word(cursor + 8);
    const method = word(cursor + 10);
    const crc = long(cursor + 16);
    const packed = long(cursor + 20);
    const size = long(cursor + 24);
    const length = word(cursor + 28);
    const kind = word(cursor + 40) & 0xf000;
    requireTheme((flags & ~0x806) === 0 && (method === 8 || (method === 0 && packed === size)),
      'Use a stored or deflated ZIP without encryption or streaming headers.');
    total += size;
    requireTheme(total <= 16 * 1024 * 1024, 'The expanded theme exceeds 16 MiB.');
    requireTheme(length && length <= 200 && cursor + 46 + length <= end);
    const path = decode.decode(bytes.subarray(cursor + 46, cursor + 46 + length));
    const name = path.toLowerCase();
    const folder = name.endsWith('/');
    requireTheme(/^[a-zA-Z0-9_-][a-zA-Z0-9_.-]*(?:\/[a-zA-Z0-9_-][a-zA-Z0-9_.-]*)*\/?$/.test(path) &&
      !/\.(?:\/|$)/.test(name) && (!kind || kind === (folder ? 0x4000 : 0x8000)) &&
      (!folder || !size) && !entries.has(name), 'Unsafe or duplicate ZIP path.');

    // Require ordered, contiguous records, with both headers agreeing.
    requireTheme(long(cursor + 42) === local && local + 30 <= directory && long(local) === 0x04034b50 &&
      word(local + 6) === flags && word(local + 8) === method && long(local + 14) === crc &&
      long(local + 18) === packed && long(local + 22) === size && word(local + 26) === length &&
      decode.decode(bytes.subarray(local + 30, local + 30 + length)) === path);
    const start = local + 30 + length + word(local + 28);
    checkExtra(local + 30 + length, word(local + 28));
    checkExtra(cursor + 46 + length, word(cursor + 30));
    local = start + packed;
    requireTheme(local <= directory);
    entries.set(name, { method, crc, size, data: bytes.subarray(start, local) });
    cursor += 46 + length + word(cursor + 30) + word(cursor + 32);
  }
  requireTheme(local === directory && cursor === end);
  const files = [...entries.keys()];
  const roots = files.filter(path => /(^|\/)readme\.md$/.test(path));
  requireTheme(roots.length === 1, 'Expected one theme with one readme.md.');
  const root = roots[0].slice(0, -'readme.md'.length);
  requireTheme(root.split('/').length <= 2 && files.every(path => path.startsWith(root) &&
    (!path.endsWith('/skeleton-auto.css') || path === root + 'skeleton-auto.css') &&
    !path.split('/').slice(0, -1).some((_, i, parts) => entries.has(parts.slice(0, i + 1).join('/')))),
    'Choose a single theme folder.');
  return name => entries.get(root + name);
}

async function themeText(entry, limit) {
  requireTheme(entry?.size && entry.size <= limit && entry.data.length <= limit,
    'Missing or oversized readme.md or skeleton-auto.css.');
  let bytes = entry.data;
  if (entry.method === 8) {
    // Bound actual output too, even if both size fields are wrong. Feed the
    // inflater small chunks so a single write cannot expand the whole ZIP.
    bytes = new Uint8Array(entry.size);
    let input = 0;
    const source = new ReadableStream({
      pull(controller) {
        if (input >= entry.data.length) return controller.close();
        controller.enqueue(entry.data.subarray(input, input + 512));
        input += 512;
      },
    });
    const reader = source.pipeThrough(new DecompressionStream('deflate-raw')).getReader();
    let offset = 0;
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        requireTheme(offset + value.length <= bytes.length, 'Expanded text exceeds its ZIP size.');
        bytes.set(value, offset);
        offset += value.length;
      }
      requireTheme(offset === bytes.length);
    } finally {
      await reader.cancel();
    }
  }
  let crc = -1;
  for (const byte of bytes) {
    crc ^= byte;
    for (let i = 0; i < 8; i++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  requireTheme((~crc >>> 0) === entry.crc, 'Damaged theme text. Download a fresh copy.');
  const text = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  requireTheme(!text.includes('\0'));
  return text;
}

// Only literal hex declarations in one simple :root block. No stylesheet,
// DOM parser or browser colour parser ever receives the source text.
function themeColours(css, variables) {
  const parts = [];
  let cursor = 0;
  for (;;) {
    const open = css.indexOf('/*', cursor);
    if (open < 0) break;
    const close = css.indexOf('*/', open + 2);
    requireTheme(close >= 0, 'Unclosed CSS comment.');
    parts.push(css.slice(cursor, open));
    cursor = close + 2;
  }
  parts.push(css.slice(cursor));
  const clean = parts.join(' ');
  const blocks = clean.split(':root');
  requireTheme(blocks.length === 2 &&
    /(?:^|})\s*$/.test(blocks[0]) && /^\s*\{[^{}]*\}/.test(blocks[1]),
    'Expected one simple :root palette in skeleton-auto.css.');
  const declarations = blocks[1].split('}', 1)[0].split('{')[1].split(';').map(s => s.trim());
  return variables.map(variable => {
    const values = declarations.filter(s => s.split(':', 1)[0].trim() === variable);
    const match = values[0]?.match(/^--[\w-]+\s*:\s*#([a-f0-9]{3}|[a-f0-9]{6})$/i);
    requireTheme(values.length === 1 && match, 'Expected one #RGB or #RRGGBB value for ' + variable + '.');
    const hex = match[1].toLowerCase();
    return '#' + (hex.length === 3 ? hex.replace(/./g, '$&$&') : hex);
  });
}

async function readLinkStack(file) {
  requireTheme(file.size <= 8 * 1024 * 1024, 'Choose a ZIP up to 8 MiB.');
  const entry = themeDirectory(new Uint8Array(await file.arrayBuffer()));
  const readme = await themeText(entry('readme.md'), 16 * 1024);
  function field(key) {
    const lines = readme.split(/\r?\n/).map(line => line.trim().replace(/^[*-]\s*/, ''))
      .filter(line => line.startsWith(key + ':'));
    requireTheme(lines.length === 1, 'Expected one ' + key + ' in readme.md.');
    return lines[0].slice(key.length + 1).trim();
  }
  const name = field('Theme Name');
  const version = field('Theme Version');
  const css = entry('skeleton-auto.css');
  let background, theme, description;
  if (name === 'Galaxy' && version === '2.1') {
    const keys = ['--bgColor', '--bgColor2', '--accentColor'];
    const [glass, base, accent] = themeColours(await themeText(css, 96 * 1024), keys);
    background = 'galaxy';
    theme = { background: base, glass, accent, text: '#ffffff' };
    description = keys.join(', ') + '. Local radial gradient and drifting stars replace the parallax animation.';
  } else if (name === 'PolySleek' && version === '1.2') {
    const keys = ['--background-color', '--menu-active-text-color', '--button-background-color', '--button-text-color'];
    const [base, accent, glass, text] = themeColours(await themeText(css, 96 * 1024), keys);
    background = 'polysleek';
    theme = { background: base, glass, accent, text };
    description = keys.join(', ') + '. Drifting connected dots replace interactive Particles.js.';
  } else if (name === 'Cloudy Storm' && version === '1.4') {
    requireTheme(css?.size && entry('extra/custom-body-end.blade.php')?.size &&
      entry('extra/custom-assets/fog.png')?.size && entry('extra/custom-assets/three.min.js')?.size,
      'Incomplete Cloudy Storm 1.4 package.');
    background = 'cloudy-storm';
    theme = { background: '#11111f', glass: '#202338', accent: '#c6dcff', text: '#ffffff' };
    description = 'Fixed fog palette. Local clouds, rain and slow illumination replace Three.js, fog.png and lightning. No flashes.';
  } else {
    throw new ThemeError('Unsupported theme or version. Choose Galaxy 2.1, PolySleek 1.2 or Cloudy Storm 1.4.');
  }
  return { name: name + ' ' + version, style: { theme, background }, description };
}
