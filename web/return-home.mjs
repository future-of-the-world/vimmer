// Check for open dialogs before their own Escape handlers can dismiss them.
window.addEventListener('keydown', event => {
  if (event.key !== 'Escape' || event.defaultPrevented || event.repeat || event.isComposing ||
      event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  if ([...document.querySelectorAll('dialog[open], [aria-modal="true"]')]
    .some(dialog => dialog.getClientRects().length > 0)) return;
  event.preventDefault();
  location.assign('/');
}, { capture: true });
