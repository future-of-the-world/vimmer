import { createVmsPractice } from '../vimmer-preview-core.mjs';

const keys = {
  h: 'h (left)', j: 'j (down)', k: 'k (up)', l: 'l (right)',
  a: 'a (+1)', s: 's (+3)', d: 'd (+5)', f: 'f (half step)',
  g: 'g (cycle)', "'": 'apostrophe (reverse ink)',
  '(': 'opening parenthesis', ')': 'closing parenthesis',
};
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');

function button(label, className) {
  const control = document.createElement('button');
  control.type = 'button';
  control.textContent = label;
  if (className) control.className = className;
  return control;
}

function addPractice(guide, source, index) {
  const demo = guide.querySelector('.guide-demo');
  const toggle = button('Try the keys', 'guide-try');
  const panel = document.createElement('section');
  panel.id = `practice-${index + 1}`;
  panel.className = 'practice';
  panel.hidden = true;
  panel.tabIndex = 0;
  panel.setAttribute('aria-label', `${guide.querySelector('h2').textContent} practice`);
  toggle.setAttribute('aria-controls', panel.id);
  toggle.setAttribute('aria-expanded', 'false');
  guide.querySelector('.guide-actions').prepend(toggle);
  guide.querySelector('.guide-copy').append(panel);

  panel.innerHTML = `
    <p class="practice-task"></p>
    <p class="practice-hint">Type the highlighted key or use the buttons.</p>
    <div class="practice-sequence" aria-hidden="true"></div>
    <div class="practice-keys" role="group" aria-label="Practice keys"></div>
    <p class="practice-status" role="status"></p>
  `;
  panel.querySelector('.practice-task').textContent = guide.dataset.task;
  if (source.includes('g')) {
    panel.querySelector('.practice-hint').append(' A recorded cycle plays when the outermost g closes.');
  }
  const status = panel.querySelector('.practice-status');
  const sequence = panel.querySelector('.practice-sequence');
  const steps = Array.from(source, key => {
    const element = document.createElement('kbd');
    element.textContent = key;
    sequence.append(element);
    return element;
  });
  const controls = panel.querySelector('.practice-keys');
  const focusAfterClick = event => {
    if (event.detail) panel.focus({ preventScroll: true });
  };
  for (const key of new Set(source)) {
    const control = button(key);
    control.setAttribute('aria-label', keys[key]);
    control.addEventListener('click', event => {
      enter(key);
      focusAfterClick(event);
    });
    controls.append(control);
  }
  const reset = button('Reset', 'practice-reset');
  controls.append(reset);

  const canvas = document.createElement('canvas');
  canvas.className = 'guide-practice-canvas';
  canvas.width = 960;
  canvas.height = 540;
  canvas.hidden = true;
  canvas.setAttribute('aria-label', 'Your drawing');
  demo.after(canvas);

  let load, picture, frame;
  let entered = 0, shown = 0, target = 0;

  function updateStatus(wrong = false) {
    steps.forEach((step, i) => {
      step.classList.toggle('is-entered', i < entered);
      step.classList.toggle('is-next', i === entered);
    });
    status.textContent = entered === source.length ? 'Lesson complete.'
      : `${wrong ? 'Not quite. ' : ''}Step ${entered + 1} of ${source.length}: press ${keys[source[entered]]}.`;
  }

  function draw() {
    if (!picture) return;
    const to = picture.timeAtOffset(entered);
    if (to === target) return;
    cancelAnimationFrame(frame);
    const from = shown;
    target = to;
    if (reducedMotion.matches) {
      picture.render(shown = to, true);
      return;
    }
    const duration = Math.min(2400, to - from);
    let start;
    const tick = now => {
      start ??= now;
      const fraction = reducedMotion.matches ? 1 : Math.min(1, (now - start) / duration);
      picture.render(shown = from + (to - from) * fraction, true);
      if (fraction < 1) frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
  }

  function restart() {
    cancelAnimationFrame(frame);
    entered = shown = target = 0;
    picture?.render(0, true);
    updateStatus();
  }

  function enter(key) {
    if (entered === source.length || panel.hidden) return;
    if (key !== source[entered]) {
      updateStatus(true);
      return;
    }
    entered++;
    updateStatus();
    draw();
  }

  panel.addEventListener('keydown', event => {
    if (event.key.length !== 1 || event.key === ' ' || event.ctrlKey || event.metaKey || event.altKey) return;
    event.preventDefault();
    if (!event.repeat) enter(event.key);
  });
  reset.addEventListener('click', event => {
    restart();
    focusAfterClick(event);
  });
  toggle.addEventListener('click', () => {
    const open = panel.hidden;
    panel.hidden = canvas.hidden = !open;
    demo.hidden = open;
    guide.classList.toggle('is-practising', open);
    toggle.setAttribute('aria-expanded', String(open));
    toggle.textContent = open ? 'Watch example' : 'Try the keys';
    restart();
    if (!open) return;
    panel.focus({ preventScroll: true });
    load ??= createVmsPractice(canvas, source).then(result => {
      picture = result;
      if (!panel.hidden) {
        picture.render(0, true);
        draw();
      }
    }).catch(error => {
      load = undefined;
      if (!panel.hidden) status.textContent = 'Practice could not load. Close and reopen it to retry.';
      console.warn('Could not load Vimmer practice:', error);
    });
  });
}

for (const [index, guide] of Array.from(document.querySelectorAll('.guide')).entries()) {
  const script = new URL(guide.querySelector('.guide-play').href).searchParams.get('start');
  const demo = guide.querySelector('vimmer-preview');
  demo.setAttribute('width', '960');
  demo.setAttribute('script', script);
  addPractice(guide, script.replace(/[ \t\r\n]/g, ''), index);
}
import('../vimmer-preview.mjs');
