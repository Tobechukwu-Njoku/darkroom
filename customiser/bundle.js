'use strict';

// Allow room for both public text fields and the envelope even when the
// compact appearance file is exactly 16 KiB. Never copy a form or environment.
const bundleLimit = maxBytes + 2 * 1024;
const bundleFormat = 'darkroom-studio';

function requireFields(value, keys) {
  if (!value || typeof value !== 'object' || Array.isArray(value) ||
      Object.keys(value).length !== keys.length ||
      !keys.every(key => Object.hasOwn(value, key))) throw new Error();
}

function validateBundle(bundle) {
  requireFields(bundle, ['format', 'version', 'site', 'appearance']);
  if (bundle.format !== bundleFormat || bundle.version !== 1) throw new Error();
  const { site, appearance } = bundle;
  requireFields(site, ['name', 'slogan', 'galleries']);
  for (const [value, input] of [[site.name, 'siteName'], [site.slogan, 'siteSlogan']]) {
    if (!validText(value) || value.includes('\n') || value !== value.trim() ||
        value.length > byId(input).maxLength) throw new Error();
  }
  // Check the exact value Studio can reproduce, including built-in order.
  if (typeof site.galleries !== 'string') throw new Error();
  const ids = site.galleries.split(',');
  if (site.galleries !== 'auto' &&
      layouts.filter(id => ids.includes(id)).join(',') !== site.galleries) throw new Error();
  const fields = validateAppearance(appearance);
  if (new Blob([JSON.stringify(appearance)]).size > maxBytes) throw new Error();
  return fields + Object.keys(bundle).length + Object.keys(site).length;
}

function studioBundle(site, appearance) {
  const bundle = { format: bundleFormat, version: 1, site, appearance };
  validateBundle(bundle);
  return bundle;
}

function readSettings(bytes) {
  if (bytes.byteLength > backupLimit) throw new Error();
  const text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes);
  const data = JSON.parse(text);
  const backup = data.format === backupFormat;
  const standalone = !Object.hasOwn(data, 'format');
  if (!backup && bytes.byteLength > (standalone ? maxBytes : bundleLimit)) throw new Error();
  const fields = backup ? validateBackup(data) : standalone ? validateAppearance(data) : validateBundle(data);
  // JSON.parse collapses duplicate keys and turns 16.0 or 16e0 into integers.
  // Check the original tokens across the whole file, skipping quoted strings.
  const structure = text.replace(/"(?:[^"\\]|\\.)*"/gu, '""').replace(/\b(true|false)\b/g, '');
  if (structure.split(':').length - 1 !== fields || /[-.eE]/.test(structure)) throw new Error();
  return standalone ? { appearance: data } : data;
}
