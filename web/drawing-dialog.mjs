export function bindBackdropDismiss(dialog, dismiss, panel = dialog) {
  let startedOnBackdrop = false;
  const isBackdrop = event => {
    if (event.target !== dialog) return false;
    const { left, top, right, bottom } = panel.getBoundingClientRect();
    return event.clientX < left || event.clientX >= right ||
      event.clientY < top || event.clientY >= bottom;
  };
  // A drag from inside the card must not count as a backdrop click.
  dialog.addEventListener('pointerdown', event => {
    startedOnBackdrop = event.button === 0 && isBackdrop(event);
  });
  dialog.addEventListener('click', event => {
    const shouldDismiss = startedOnBackdrop && isBackdrop(event);
    startedOnBackdrop = false;
    if (shouldDismiss) dismiss();
  });
}

export function drawingSizeLabel({ width, height }) {
  const columns = Math.ceil(width), rows = Math.ceil(height);
  const label = document.createElement('small');
  label.className = 'drawing-size';
  label.textContent = `${columns} × ${rows}`;
  label.setAttribute('role', 'note');
  label.setAttribute('aria-label', `Drawing size: ${columns} by ${rows} Vimmer cells`);
  return label;
}
