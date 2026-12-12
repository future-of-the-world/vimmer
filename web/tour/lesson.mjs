import { createVmsPractice } from '../vimmer-preview-core.mjs';
import { bindPointerFocus } from '../pointer-focus.mjs';
import { sendDrawing } from '../drawing-handoff.mjs';

const keys = {
  h: 'h (left)', j: 'j (down)', k: 'k (up)', l: 'l (right)',
  a: 'a (+1)', s: 's (+3)', d: 'd (+5)', f: 'f (half step)',
  g: 'g (cycle)', "'": 'apostrophe (reverse ink)',
  ';': 'semicolon (link)',
};
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
let closePractice, jumpScrollY;

function addPractice(guide, source, index) {
  const demo = guide.querySelector('.guide-demo');
  const toggle = document.createElement('button');
  toggle.type = 'button';
  toggle.className = 'guide-try';
  toggle.textContent = 'Try the keys';
  const panel = document.createElement('section');
  panel.id = `practice-${index + 1}`;
  panel.className = 'practice';
  panel.dataset.escapeLocal = '';
  panel.hidden = true;
  panel.tabIndex = 0;
  panel.setAttribute('aria-label', `${guide.querySelector('h2').textContent} practice`);
  toggle.setAttribute('aria-controls', panel.id);
  toggle.setAttribute('aria-expanded', 'false');
  guide.querySelector('.guide-actions').prepend(toggle);
  guide.querySelector('.guide-copy').append(panel);

  panel.innerHTML = `
    <p class="practice-task"></p>
    <p class="practice-hint">Type the highlighted key. Use <kbd>Delete</kbd> or <kbd>Backspace</kbd> to undo one key. Press <kbd>Esc</kbd> to return to the lesson.</p>
    <div class="practice-sequence" aria-hidden="true"></div>
    <p class="practice-status" role="status"></p>
  `;
  panel.querySelector('.practice-task').textContent = guide.dataset.task;
  if (source.includes(';')) {
    panel.querySelector('.practice-hint').append(' Press ; to start a link and ; again to draw it. A modifier before ; starts a nested link.');
  }
  if (/^[asdf']*g/.test(source)) {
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
  const canvas = document.createElement('canvas');
  canvas.className = 'guide-practice-canvas';
  canvas.width = 960;
  canvas.height = 540;
  canvas.hidden = true;
  canvas.setAttribute('aria-label', 'Your drawing');
  canvas.addEventListener('click', () => panel.focus({ preventScroll: true }));
  demo.after(canvas);

  let load, picture, frame;
  let entered = 0, shown = 0, target = 0;

  function updateStatus(wrong = false) {
    steps.forEach((step, i) => {
      step.classList.toggle('is-entered', i < entered);
      step.classList.toggle('is-next', i === entered);
    });
    status.textContent = entered === source.length
      ? (picture && shown === target ? 'Lesson complete.' : 'Drawing…')
      : `${wrong ? 'Not quite. ' : ''}Step ${entered + 1} of ${source.length}: press ${keys[source[entered]]}.`;
  }

  function draw() {
    if (!picture) return;
    const to = picture.timeAtOffset(entered);
    if (to === target) return;
    cancelAnimationFrame(frame);
    const from = shown;
    const undoing = to < target;
    target = to;
    if (undoing || reducedMotion.matches) {
      picture.render(shown = to, true);
      return;
    }
    // A closing g releases the whole recording at preview speed. Keep
    // individual moves and links responsive even when keys arrive quickly.
    const duration = source[entered - 1] === 'g'
      ? to - from : Math.max(100, Math.min(180, (to - from) / 3));
    let start;
    const tick = now => {
      start ??= now;
      const fraction = reducedMotion.matches ? 1 : Math.min(1, (now - start) / duration);
      shown = fraction === 1 ? to : from + (to - from) * fraction;
      picture.render(shown, true);
      if (fraction < 1) frame = requestAnimationFrame(tick);
      else if (entered === source.length) updateStatus();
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
    draw();
    updateStatus();
  }

  panel.addEventListener('keydown', event => {
    if (event.ctrlKey || event.metaKey || event.altKey || event.isComposing) return;
    if (event.key === 'Delete' || event.key === 'Backspace') {
      event.preventDefault();
      if (!event.repeat && entered > 0) {
        entered--;
        updateStatus();
        draw();
      }
    } else if (event.key.length === 1 && event.key !== ' ') {
      event.preventDefault();
      if (!event.repeat) enter(event.key);
    }
  });
  function setPracticeOpen(open) {
    panel.hidden = canvas.hidden = !open;
    demo.hidden = open;
    guide.classList.toggle('is-practising', open);
    toggle.setAttribute('aria-expanded', String(open));
    restart();
  }

  toggle.addEventListener('click', () => {
    closePractice?.();
    setPracticeOpen(true);
    closePractice = () => {
      setPracticeOpen(false);
      closePractice = undefined;
      return toggle;
    };
    panel.focus({ preventScroll: true });
    load ??= createVmsPractice(canvas, source).then(result => {
      picture = result;
      if (!panel.hidden) {
        picture.render(0, true);
        draw();
        updateStatus();
      }
    }).catch(error => {
      load = undefined;
      if (!panel.hidden) status.textContent = 'Practice could not load. Close and reopen it to retry.';
      console.warn('Could not load Vimmer practice:', error);
    });
  });
  return toggle;
}

const guides = [...document.querySelectorAll('.guide')];
const headings = guides.map(guide => guide.querySelector('h2'));
bindPointerFocus(document.querySelector('.guides'), '.guide-actions button', () => !closePractice);
for (const [index, guide] of guides.entries()) {
  const heading = headings[index];
  heading.tabIndex = -1;
  const play = guide.querySelector('.guide-play');
  const script = guide.querySelector('.guide-script').textContent.trim();
  const note = document.createElement('p');
  note.setAttribute('role', 'status');
  note.hidden = true;
  play.parentElement.after(note);
  play.addEventListener('click', async () => {
    if (play.getAttribute('aria-busy') === 'true') return;
    play.setAttribute('aria-busy', 'true');
    note.hidden = true;
    try {
      await sendDrawing(new URL(`/canvas?from=lesson-${index + 1}`, location.origin), () => ({ kind: 'vms', data: script }));
    } catch (error) {
      note.textContent = error.message;
      note.hidden = false;
    } finally {
      play.removeAttribute('aria-busy');
    }
  });
  const demo = guide.querySelector('vimmer-preview');
  demo.setAttribute('width', '960');
  demo.setAttribute('loop-pause', '1500');
  demo.setAttribute('script', script);
  const practice = addPractice(guide, script.replace(/[ \t\r\n]/g, ''), index);
  function selectAction(action) {
    practice.classList.toggle('is-selected', action === practice);
    play.classList.toggle('is-selected', action === play);
  }
  selectAction(practice);
  for (const action of [practice, play]) {
    action.addEventListener('focus', () => {
      selectAction(action);
      jumpScrollY = window.scrollY;
    });
  }
}

function lessonAtScroll() {
  const { scrollHeight, clientHeight } = document.scrollingElement;
  const atEnd = window.scrollY > 0 && scrollHeight - clientHeight - window.scrollY <= 1;
  return atEnd ? guides.length - 1 : Math.max(0, guides.findLastIndex(guide => guide.getBoundingClientRect().top <= 1));
}

function focusLesson(index, target = headings[index]) {
  if (index === 0) {
    // Keep the tour intro above the first lesson when returning to the top.
    window.scrollTo({ top: 0, behavior: 'instant' });
  } else {
    guides[index].scrollIntoView({ block: 'start', behavior: 'instant' });
  }
  if (index !== 0 || target !== headings[index]) {
    target.scrollIntoView({ block: 'nearest', behavior: 'instant' });
  }
  target.focus({ preventScroll: true });
  jumpScrollY = window.scrollY;
}

const returnLesson = new URLSearchParams(location.search).get('lesson');
if (/^[1-9][0-9]*$/.test(returnLesson ?? '')) {
  const index = Number(returnLesson) - 1;
  const play = guides[index]?.querySelector('.guide-play');
  if (play) focusLesson(index, play);
}

document.addEventListener('keydown', event => {
  if (!['h', 'j', 'k', 'l', 'Enter', 'Escape'].includes(event.key)) return;
  if (event.defaultPrevented || event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  if (event.key === 'Escape') {
    if (closePractice && !event.repeat) {
      event.preventDefault();
      closePractice().focus();
      jumpScrollY = window.scrollY;
    }
    return;
  }

  const active = document.activeElement;
  const onPage = active === document.body || active === document.documentElement;
  if (active.isContentEditable || (!onPage && !active.matches('.guide h2, .guide-actions button'))) return;

  const guide = active.closest('.guide');
  if (event.key === 'h' || event.key === 'l' || event.key === 'Enter') {
    const enter = event.key === 'Enter';
    // Buttons already handle Enter natively when they have focus.
    if (enter && !onPage && !headings.includes(active)) return;
    const lesson = guide ?? guides[lessonAtScroll()];
    if (lesson.classList.contains('is-practising')) return;
    event.preventDefault();
    if (enter && event.repeat) return;
    const action = lesson.querySelector(enter ? '.guide-actions .is-selected' : event.key === 'h' ? '.guide-try' : '.guide-play');
    action.focus();
    jumpScrollY = window.scrollY;
    if (enter) action.click();
    return;
  }

  // Keep the focused lesson as the anchor for consecutive jumps, even when
  // the end of the page prevents its card from aligning with the viewport top.
  const focused = jumpScrollY === window.scrollY ? guides.indexOf(guide) : -1;
  const current = focused < 0 ? lessonAtScroll() : focused;
  const next = event.key === 'j' ? current + 1 : Math.max(0, current - 1);
  event.preventDefault();
  if (!guides[next]) return;
  focusLesson(next);
});

import('../vimmer-preview.mjs');
