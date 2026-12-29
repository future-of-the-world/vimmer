const { group, state, label, gallery } = window.fixture;
const $ = selector => document.querySelector(selector);
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
async function wait(check) {
  const until = performance.now() + 30000;
  while (performance.now() < until) {
    const result = check();
    if (result) return result;
    await sleep(20);
  }
  throw Error(`Timed out: ${check}`);
}
function input(el, value) {
  el.value = value;
  el.dispatchEvent(new Event('input', { bubbles: true }));
}
function key(el, key, code) {
  for (const type of ['keydown', 'keyup'])
    el.dispatchEvent(new KeyboardEvent(type, { key, code, bubbles: true, cancelable: true }));
}

async function tour() {
  for (const preview of document.querySelectorAll('vimmer-preview')) preview.setAttribute('static', '');
  if (state === 'intro') return;
  const number = state === 'reverse' ? 5 : Number(state.split('-')[1] || 1);
  const guide = document.querySelectorAll('.guide')[number - 1];
  const panel = guide.querySelector('.practice');
  if (state === 'play') guide.querySelector('.guide-play').focus();
  else if (!state.startsWith('lesson-')) {
    guide.querySelector('.guide-try').click();
    const status = panel.querySelector('.practice-status');
    // Wait for the practice renderer's first update before freezing feedback.
    await wait(() =>
      guide
        .querySelector('.guide-practice-canvas')
        .getContext('2d')
        .getImageData(0, 0, 960, 540)
        .data.some(n => n),
    );
    if (state === 'error') status.textContent = label;
    for (const ch of { left: 'lj', down: 'l', up: 'ljh', reverse: 'al' }[state] || '') key(panel, ch);
    if (state === 'wrong') key(panel, 'x', 'KeyX');
    if (['complete', 'drawing'].includes(state)) {
      for (const step of panel.querySelectorAll('.practice-sequence kbd')) key(panel, step.textContent);
      await wait(() => status.textContent === 'Lesson complete.');
      if (state === 'drawing') status.textContent = 'Drawing…';
    }
  }
  guide.scrollIntoView({ block: 'center', behavior: 'instant' });
}

try {
  document.title = `${label} — ${document.title}`;
  await document.fonts.ready;
  if (gallery) {
    if (state === 'unavailable') {
      await wait(() => $('#shelf-status').textContent);
    } else if (state !== 'noscript' && !(group === 'gallery' && state === 'missing')) {
      const { show } = await import('./gallery.mjs');
      await show({ $, wait, input });
      await wait(() =>
        [...document.querySelectorAll('#drawings li:not([hidden]) svg:not([hidden])')].every(svg => svg.firstChild),
      );
    }
  } else if (group === 'home') {
    if (state !== 'missing')
      document.querySelectorAll('.actions a')[['canvas', 'tour', 'gallery'].indexOf(state)].focus();
  } else if (group === 'tour') await tour();
  else await (await import('./canvas.mjs')).show({ $, key, wait, sleep });
  await document.fonts.ready;
  document.documentElement.dataset.snapshot = 'ready';
} catch (error) {
  document.documentElement.dataset.snapshot = 'failed';
  console.error('Snapshot failed:', location.pathname, error);
}
