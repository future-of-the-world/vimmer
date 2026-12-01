import { createVmsPractice } from '../vimmer-preview-core.mjs';

const keys = {
  h: 'h (left)', j: 'j (down)', k: 'k (up)', l: 'l (right)',
  a: 'a (+1)', s: 's (+3)', d: 'd (+5)', f: 'f (half step)',
  g: 'g (cycle)', "'": 'apostrophe (reverse ink)',
  '(': 'opening parenthesis', ')': 'closing parenthesis',
};
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');

function addPractice(guide, source, index, openPractice) {
  const demo = guide.querySelector('.guide-demo');
  const toggle = document.createElement('button');
  toggle.type = 'button';
  toggle.className = 'guide-try';
  toggle.textContent = 'Try the keys';
  const panel = document.createElement('section');
  panel.id = `practice-${index + 1}`;
  panel.className = 'practice';
  panel.hidden = true;
  panel.tabIndex = 0;
  panel.setAttribute('aria-label', `${guide.querySelector('h2').textContent} practice`);
  toggle.setAttribute('aria-controls', panel.id);
  guide.querySelector('.guide-actions').prepend(toggle);
  guide.querySelector('.guide-copy').append(panel);

  panel.innerHTML = `
    <p class="practice-task"></p>
    <p class="practice-hint">Type the highlighted key. Use <kbd>Delete</kbd> or <kbd>Backspace</kbd> to undo one key.</p>
    <div class="practice-sequence" aria-hidden="true"></div>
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
    status.textContent = entered === source.length ? 'Lesson complete.'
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
  toggle.addEventListener('click', openPractice);

  function setOpen(open) {
    panel.hidden = canvas.hidden = !open;
    demo.hidden = open;
    guide.classList.toggle('is-practising', open);
    restart();
    if (!open) return;
    panel.focus({ preventScroll: true });
    panel.scrollIntoView({ block: 'nearest' });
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
  }
  return { toggle, setOpen };
}

const intro = document.querySelector('.guides-intro');
const list = document.querySelector('.guides');
const picker = document.createElement('label');
picker.className = 'guide-picker';
const select = document.createElement('select');
picker.append('Lesson ', select);
list.before(picker);

let selected, action, practising = false;
const lessons = Array.from(list.children, (item, index) => {
  const guide = item.querySelector('.guide');
  const heading = guide.querySelector('h2');
  heading.dataset.lesson = String(index + 1).padStart(2, '0');
  select.add(new Option(`${index + 1}. ${heading.textContent}`, index));
  const play = guide.querySelector('.guide-play');
  const script = new URL(play.href).searchParams.get('start');
  const demo = guide.querySelector('vimmer-preview');
  demo.setAttribute('width', '960');
  demo.setAttribute('script', script);
  const { toggle, setOpen } = addPractice(guide, script.replace(/[ \t\r\n]/g, ''), index, () => {
    // Back can close the exercise on touch devices without an extra button.
    history.pushState({ practiceLesson: index + 1 }, '');
    showPractice(true);
  });
  const actions = [toggle, play];
  actions.forEach((control, i) => control.addEventListener('focus', () => selectAction(i)));
  return { item, actions, setOpen };
});

function selectAction(index, focus = false) {
  action = index;
  lessons[selected].actions.forEach((control, i) => control.classList.toggle('is-selected', i === action));
  if (focus) lessons[selected].actions[action].focus({ preventScroll: true });
}

function selectLesson(index, focus = false) {
  if (selected !== index) {
    lessons.forEach(({ item }, i) => { item.hidden = i !== index; });
    select.selectedIndex = selected = index;
  }
  selectAction(0, focus);
}

function showPractice(open) {
  practising = intro.hidden = picker.hidden = open;
  lessons[selected].setOpen(open);
  if (!open) selectAction(0, true);
}

function lessonIndex(value) {
  const number = Number(value);
  return String(number) === String(value) && Number.isInteger(number) && number > 0 && number <= lessons.length
    ? number - 1 : undefined;
}

select.addEventListener('change', () => selectLesson(select.selectedIndex));
window.addEventListener('popstate', event => {
  const practice = lessonIndex(event.state?.practiceLesson);
  if (practising) showPractice(false);
  if (practice !== undefined) {
    selectLesson(practice);
    showPractice(true);
  }
});
window.addEventListener('keydown', event => {
  if (event.defaultPrevented || event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  if (event.key === 'Escape') {
    event.preventDefault();
    if (event.repeat) return;
    if (practising) history.back();
    else location.assign('/');
    return;
  }
  if (practising) return;
  if (event.key === 'j' || event.key === 'k') {
    event.preventDefault();
    const next = selected + (event.key === 'j' ? 1 : -1);
    if (next >= 0 && next < lessons.length) selectLesson(next, true);
  } else if (event.key === 'h' || event.key === 'l') {
    event.preventDefault();
    selectAction(event.key === 'h' ? 0 : 1, true);
  } else if (event.key === 'Enter' && event.target !== select) {
    event.preventDefault();
    if (!event.repeat) lessons[selected].actions[action].click();
  }
});

const practice = lessonIndex(history.state?.practiceLesson);
selectLesson(practice ?? lessonIndex(new URLSearchParams(location.search).get('lesson')) ?? 0);
if (practice !== undefined) showPractice(true);
import('../vimmer-preview.mjs');
