'use strict';

// Keep the destination out of Studio settings, previews and exports.
(() => {
  const dialog = byId('qr');
  let input = byId('qrUrl');
  const status = byId('qrStatus');
  const result = byId('qrResult');
  const destination = byId('qrDestination');
  const canvas = byId('qrPreview');
  const download = byId('downloadQr');

  function problem(text) {
    const invalid = 'Paste a complete public http:// or https:// link with a valid host and no spaces.';
    if (text.length > 512 || new TextEncoder().encode(text).length > 512) {
      return 'Use a shorter link (up to 512 UTF-8 bytes). Try the gallery address instead.';
    }
    const authority = /^https?:\/\/([^/?#]+)/i.exec(text)?.[1];
    if (!authority) return invalid;
    if (authority.includes('@')) return 'Use a public link without a username or password.';
    // Reject syntax the browser would silently repair, including empty ports.
    if (authority.includes('%') || authority.endsWith(':') ||
        /[\s\p{Cc}\p{Cs}\p{Bidi_Control}\\<>"{}|^]|%(?![\da-f]{2})/iu.test(text)) return invalid;
    let url;
    try {
      url = new URL(text);
    } catch {
      return invalid;
    }
    if (url.username || url.password || url.port === '0') return invalid;
    const host = url.hostname;
    if (!host.startsWith('[') && (host.length > 253 || host.split('.').some(label =>
      !/^[a-z0-9-]{1,63}$/i.test(label) || label.startsWith('-') || label.endsWith('-')))) return invalid;
    return '';
  }

  function draw(text) {
    // Encode the pasted bytes, never URL.href. Signal UTF-8 for non-ASCII links.
    const { QrCode, QrSegment } = qrcodegen;
    const bytes = new TextEncoder().encode(text);
    const segments = [QrSegment.makeBytes(bytes)];
    if (bytes.length !== text.length) segments.unshift(QrSegment.makeEci(26));
    const code = QrCode.encodeSegments(segments, QrCode.Ecc.QUARTILE);
    const border = 4;
    const size = code.size + 2 * border;
    const scale = Math.ceil(1200 / size);
    canvas.width = canvas.height = size * scale;
    const context = canvas.getContext('2d');
    context.fillStyle = 'white';
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.fillStyle = 'black';
    for (let y = 0; y < code.size; y++) {
      for (let x = 0; x < code.size; x++) {
        if (code.getModule(x, y)) {
          context.fillRect((x + border) * scale, (y + border) * scale, scale, scale);
        }
      }
    }
  }

  function clearResult() {
    result.hidden = true;
    destination.textContent = '';
    canvas.width = canvas.height = 0;
    status.textContent = '';
    input.removeAttribute('aria-invalid');
  }

  function clear() {
    input = freshTextField(input);
    clearResult();
  }

  byId('openQr').onclick = () => dialog.showModal();
  byId('closeQr').onclick = () => dialog.close();
  dialog.onclose = clear;
  window.addEventListener('pagehide', clear);
  input.oninput = clearResult;
  byId('makeQr').onclick = () => {
    clearResult();
    const text = input.value;
    const error = problem(text);
    if (error) {
      input.setAttribute('aria-invalid', 'true');
      status.textContent = error;
      input.focus();
      return;
    }
    try {
      draw(text);
    } catch {
      status.textContent = 'Could not create the code. Extract the entire Studio folder and try again.';
      return;
    }
    destination.textContent = text;
    result.hidden = false;
    download.focus();
  };
  download.onclick = () => {
    const link = document.createElement('a');
    link.href = canvas.toDataURL('image/png');
    link.download = 'darkroom-qr.png';
    link.click();
  };
})();
