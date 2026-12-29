// Opt a navigation group into sharing real DOM focus between mouse and keyboard.
export function bindPointerFocus(scope, selector, canFocus = () => true, leaveInput = null) {
  let lastX, lastY;
  scope.addEventListener('pointermove', event => {
    if (event.pointerType !== 'mouse') return;
    const { clientX, clientY } = event;
    if (clientX === lastX && clientY === lastY) return;
    lastX = clientX;
    lastY = clientY;
    if (event.buttons || event.defaultPrevented || !canFocus()) return;

    const active = scope.ownerDocument.activeElement;
    if (
      active?.isContentEditable ||
      (active !== leaveInput && active?.matches('input:not([readonly]), textarea:not([readonly]), select'))
    )
      return;
    const target = event.target.closest(selector);
    if (
      !target ||
      target === active ||
      !scope.contains(target) ||
      target.matches(':disabled, [aria-disabled="true"]') ||
      target.closest('[hidden], [inert]') ||
      !target.getClientRects().length
    )
      return;
    target.focus({ preventScroll: true });
  });
}
