export const isDirectionKey = key => ['h', 'j', 'k', 'l'].includes(key);

export function directionalTarget(active, controls, key, acrossRows = false) {
  const horizontal = key === 'h' || key === 'l';
  const forward = key === 'l' || key === 'j';
  const [start, end, crossStart, crossEnd] = horizontal
    ? ['left', 'right', 'top', 'bottom'] : ['top', 'bottom', 'left', 'right'];
  const origin = active.getBoundingClientRect();
  let best, bestDistance = Infinity, bestAlignment = Infinity;
  for (const control of controls) {
    if (control === active || control.matches(':disabled, [aria-disabled="true"]') ||
        control.closest('[hidden], [inert]') || !control.getClientRects().length) continue;
    const rect = control.getBoundingClientRect();
    const gap = forward ? rect[start] - origin[end] : origin[start] - rect[end];
    if (gap < -0.5) continue;
    const crossGap = Math.max(0, rect[crossStart] - origin[crossEnd], origin[crossStart] - rect[crossEnd]);
    // Left and right stay in the current row unless moving between the shelf and its rail.
    if (horizontal && crossGap > 0 && !acrossRows) continue;
    const distance = Math.max(0, gap) + crossGap;
    const alignment = Math.abs(rect[crossStart] + rect[crossEnd] - origin[crossStart] - origin[crossEnd]);
    if (distance < bestDistance || (distance === bestDistance && alignment < bestAlignment)) {
      best = control;
      bestDistance = distance;
      bestAlignment = alignment;
    }
  }
  return best;
}
