import { bindPointerFocus } from './pointer-focus.mjs';

const navigation = document.querySelector('.actions');
const links = [...navigation.querySelectorAll('a')];
bindPointerFocus(navigation, 'a[href]');
let selected = links.findIndex(link => link.classList.contains('button'));

function select(index) {
  links[selected].classList.remove('button');
  links[index].classList.add('button');
  selected = index;
}

const url = new URL(location.href);
const returnFrom = url.searchParams.get('from');
const returnIndex = links.findIndex(link => link.getAttribute('href') === `/${returnFrom}`);
if (returnIndex !== -1) {
  select(returnIndex);
  url.searchParams.delete('from');
  history.replaceState(history.state, '', url);
}

for (const [index, link] of links.entries()) {
  link.addEventListener('focus', () => select(index));
}

document.addEventListener('keydown', event => {
  if (event.defaultPrevented || event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey)
    return;
  const active = document.activeElement;
  const onPage = active === document.body;
  if (!onPage && !links.includes(active)) return;

  if (event.code === 'KeyH' || event.code === 'KeyL') {
    event.preventDefault();
    const offset = event.code === 'KeyH' ? -1 : 1;
    const next = Math.max(0, Math.min(links.length - 1, selected + offset));
    links[next].focus();
  } else if (event.key === 'Enter' && onPage) {
    event.preventDefault();
    links[selected].click();
  }
});
