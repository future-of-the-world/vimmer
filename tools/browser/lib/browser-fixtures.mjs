// Public clipboard-command fixtures shared by browser observations and image checks.
export function charge(distance) {
  let remaining = distance - 1;
  const fives = Math.floor(remaining / 5);
  remaining %= 5;
  const threes = Math.floor(remaining / 3);
  remaining %= 3;
  return 'd'.repeat(fives) + 's'.repeat(threes) + 'a'.repeat(remaining);
}
export function denseCrosshatch() {
  let dense = 'g';
  for (let row = 0; row < 120; row++) dense += charge(84) + (row % 2 ? 'h' : 'l') + (row < 119 ? 'fk' : '');
  dense += charge(119) + 'fj';
  for (let column = 0; column < 169; column++)
    dense += charge(60) + (column % 2 ? 'j' : 'k') + (column < 168 ? 'fl' : '');
  return dense + charge(42) + 'h' + charge(30) + 'jg';
}

export const playbackTimeoutMs = 300_000;

// Require a new move as well as an idle interpreter, so a callback that runs
// before the clipboard read or during recording cannot admit a stale frame.
export async function waitForPlayback(page, readPublic, previousMoves) {
  const deadline = Date.now() + playbackTimeoutMs;
  do {
    const state = await readPublic();
    if (state.moves > previousMoves && !state.recording && !state.replaying && !state.moving) return;
    await page.waitForTimeout(250);
  } while (Date.now() < deadline);
  throw new Error('Timed out waiting for clipboard playback to settle');
}
