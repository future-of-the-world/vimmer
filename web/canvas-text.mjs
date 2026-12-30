const tooLong = 'Text is too long';

// Keep renderer diagnostics intact. Only the recorder translates them to notices.
class TextMaskError extends Error {
  constructor(detail, notice) {
    super(detail);
    this.notice = notice;
  }
}

function symbolNotice(symbol) {
  const label = /[\p{Cc}\p{Noncharacter_Code_Point}]/u.test(symbol)
    ? 'U+' + symbol.codePointAt(0).toString(16).toUpperCase().padStart(4, '0')
    : symbol;
  return 'Cannot draw symbol ' + label;
}

// queue_text_drawing throws Rust strings, not JavaScript Error objects.
function drawingNotice(error) {
  if (error instanceof TextMaskError) return error.notice;
  switch (error) {
    case 'Wait for Vimmy to finish before drawing text.':
      return 'Wait for Vimmy to finish';
    case 'Text drawing is too large; use fewer symbols or a smaller fit.':
    case 'drawing exceeds Vimmerscript size limit; reduce --fit':
      return tooLong;
    case 'The text has no drawable ink.':
      return '';
    default:
      return 'Could not draw text';
  }
}

// Canvas uses the browser's system font fallback. The same Rust stroke encoder
// used by the CLI consumes the alpha mask at exactly two samples per cell.
export function textMask(text, [size, maxBytes, maxEdge, maxSamples]) {
  const encoder = new TextEncoder();
  if (encoder.encode(text).length > maxBytes) throw new TextMaskError('Text is too long.', tooLong);
  const segmenter = new Intl.Segmenter(undefined, { granularity: 'grapheme' });
  const lines = text
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map(line => Array.from(segmenter.segment(line.replaceAll('\t', '    ')), part => part.segment));
  const box = size * 2,
    dy = box + Math.ceil(box / 6);
  const height = (lines.length - 1) * dy + box;
  const checkSize = width => {
    if (width > maxEdge || height > maxEdge || width * height > maxSamples) {
      throw new TextMaskError('Text drawing is too large; use fewer symbols.', tooLong);
    }
  };
  let width = 1;
  checkSize(width);
  const scratch = document.createElement('canvas');
  scratch.width = scratch.height = box;
  const ctx = scratch.getContext('2d', { willReadFrequently: true });
  if (!ctx) throw new Error('The browser could not render text.');
  ctx.font = `${box}px sans-serif`;
  ctx.textAlign = 'left';
  ctx.textBaseline = 'alphabetic';
  ctx.direction = 'ltr';

  function tile(symbol) {
    const {
      width: advance,
      actualBoundingBoxLeft: left,
      actualBoundingBoxRight: right,
      actualBoundingBoxAscent: above,
      actualBoundingBoxDescent: below,
    } = ctx.measureText(symbol);
    const w = left + right,
      h = above + below;
    if (!(w > 0 && h > 0)) return null;
    // Use the font's per-glyph bearings, without letting independently fitted glyphs overlap.
    const lead = Math.max(0, -left),
      trail = Math.max(0, advance - right);
    const naturalWidth = lead + w + trail;
    const scale = Math.min(1, box / naturalWidth, box / h);
    const inkWidth = Math.min(box, Math.ceil(w * scale));
    const top = Math.max(0, Math.min(box - h * scale, box * 0.8 - above * scale));
    ctx.clearRect(0, 0, box, box);
    ctx.save();
    ctx.translate(left * scale, top + above * scale);
    ctx.scale(scale, scale);
    ctx.fillText(symbol, 0, 0);
    ctx.restore();
    const offset = Math.min(box - inkWidth, Math.round(lead * scale));
    return {
      offset,
      advance: Math.max(offset + inkWidth, Math.round(naturalWidth * scale)),
      inkWidth,
      rgba: ctx.getImageData(0, 0, inkWidth, box).data,
    };
  }

  // Canvas does not expose resolved glyph IDs. Detect the common system
  // missing-glyph box by comparing it to the raster for an unassigned symbol.
  const missing = tile('\u{10ffff}')?.rgba;
  const tiles = [];
  for (const [row, symbols] of lines.entries()) {
    let x = 0;
    for (const symbol of symbols) {
      if (/^\p{White_Space}+$/u.test(symbol)) {
        x += Math.min(box, Math.round(ctx.measureText(symbol).width));
        width = Math.max(width, x);
        checkSize(width);
        continue;
      }
      if (/\p{Cc}/u.test(symbol) || encoder.encode(symbol).length > 128) {
        throw new TextMaskError(`Cannot draw text symbol ${JSON.stringify(symbol)}.`, symbolNotice(symbol));
      }
      const ink = tile(symbol);
      if (!ink && /^\p{Default_Ignorable_Code_Point}+$/u.test(symbol)) continue;
      if (
        !ink ||
        /\p{Noncharacter_Code_Point}/u.test(symbol) ||
        (missing?.length === ink.rgba.length && ink.rgba.every((value, i) => value === missing[i]))
      ) {
        throw new TextMaskError(`No available font could draw ${JSON.stringify(symbol)}.`, symbolNotice(symbol));
      }
      const left = x + ink.offset;
      x += ink.advance;
      width = Math.max(width, x);
      checkSize(width);
      tiles.push({ left, top: row * dy, ink });
    }
  }
  const alpha = new Uint8Array(width * height);
  for (const {
    left,
    top,
    ink: { inkWidth, rgba },
  } of tiles) {
    for (let y = 0; y < box; y++) {
      const start = (top + y) * width + left;
      for (let x = 0; x < inkWidth; x++) alpha[start + x] = rgba[(y * inkWidth + x) * 4 + 3];
    }
  }
  return { width, height, alpha };
}

export function installTextDrawing(canvas, hud, keyboardScope, limits, queue, fullmapGridTop) {
  // Don't prevent Canvas startup in older browsers that can't segment text.
  if (typeof Intl.Segmenter !== 'function') return;
  const input = hud.querySelector('textarea');
  const status = hud.querySelector('[role=alert]');
  const segmenter = new Intl.Segmenter(undefined, { granularity: 'grapheme' });
  let composing = false,
    cancelHeld = false;
  const position = () => {
    const { top, width, height } = canvas.getBoundingClientRect();
    hud.style.top = `${top + fullmapGridTop(width, height) + 4}px`;
  };
  const resize = new ResizeObserver(position);
  const close = () => {
    resize.disconnect();
    hud.hidden = true;
    canvas.inert = false;
    canvas.focus();
  };
  const clearStatus = () => {
    status.textContent = '';
  };
  input.addEventListener('input', clearStatus);
  input.addEventListener('compositionstart', () => {
    composing = true;
  });
  input.addEventListener('compositionend', () => {
    composing = false;
  });
  input.addEventListener('paste', event => {
    // Paste is an addition to the recording, regardless of caret or selection.
    event.preventDefault();
    const text = event.clipboardData?.getData('text/plain').replace(/\r\n?/g, '\n');
    if (!text) return;
    const end = input.value.length;
    input.setRangeText(text, end, end, 'end');
    clearStatus();
  });
  canvas.parentElement.addEventListener('pointerdown', event => {
    if (hud.hidden) return;
    event.preventDefault();
    input.focus();
  });
  // Focus returns to Canvas immediately, but the rest of the cancel press
  // still belongs to the recorder, not to the full map or page navigation.
  window.addEventListener(
    'keydown',
    event => {
      if (!cancelHeld || event.key !== 'Escape' || !event.repeat) return;
      event.preventDefault();
      event.stopPropagation();
    },
    { capture: true },
  );
  window.addEventListener(
    'keyup',
    event => {
      if (event.key === 'Escape') cancelHeld = false;
    },
    { capture: true },
  );
  window.addEventListener('keydown', event => {
    if (
      hud.hidden ||
      event.defaultPrevented ||
      composing ||
      event.isComposing ||
      event.keyCode === 229 ||
      event.shiftKey ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey
    )
      return;
    if (event.key === 'Escape') {
      event.preventDefault();
      if (!event.repeat) {
        cancelHeld = true;
        close();
      }
    } else if (document.activeElement === input && (event.key === 'Backspace' || event.key === 'Delete')) {
      event.preventDefault();
      const end = input.value.length;
      const last = segmenter.segment(input.value).containing(end - 1);
      if (last) input.setRangeText('', last.index, end, 'end');
      clearStatus();
    } else if (document.activeElement === input && event.key === 'Enter') {
      event.preventDefault();
      if (event.repeat) return;
      clearStatus();
      if (/^[\p{White_Space}\p{Default_Ignorable_Code_Point}\u2800]*$/u.test(input.value)) return;
      try {
        const { width, height, alpha } = textMask(input.value, limits);
        queue(width, height, alpha);
        close();
      } catch (error) {
        status.textContent = drawingNotice(error);
      }
    }
  });
  canvas.addEventListener('keydown', event => {
    if (
      event.code !== 'KeyT' ||
      event.repeat ||
      event.isComposing ||
      event.defaultPrevented ||
      event.shiftKey ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      !hud.hidden ||
      !(keyboardScope() & 64)
    )
      return;
    event.preventDefault();
    event.stopPropagation();
    composing = false;
    input.value = status.textContent = '';
    position();
    resize.observe(canvas);
    hud.hidden = false;
    input.focus();
    canvas.inert = true;
  });
}
