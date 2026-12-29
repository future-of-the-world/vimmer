// Check for visible local Escape handlers before they can dismiss their panels.
window.addEventListener(
  'keydown',
  event => {
    if (
      document.documentElement.hasAttribute('data-phone') ||
      event.key !== 'Escape' ||
      event.defaultPrevented ||
      event.repeat ||
      event.isComposing ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      event.shiftKey
    )
      return;
    if (
      [...document.querySelectorAll('dialog[open], [aria-modal="true"], [data-escape-local]')].some(
        dialog => dialog.getClientRects().length > 0,
      )
    )
      return;
    event.preventDefault();
    const section = location.pathname.split('/')[1];
    location.assign(`/?from=${section}`);
  },
  { capture: true },
);
