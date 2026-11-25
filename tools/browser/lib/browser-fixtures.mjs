// Public clipboard-command fixtures shared by browser observations and image checks.
export function charge(distance) {
  let remaining = distance - 1;
  const fives = Math.floor(remaining / 5); remaining %= 5;
  const threes = Math.floor(remaining / 3); remaining %= 3;
  return 'd'.repeat(fives) + 's'.repeat(threes) + 'a'.repeat(remaining);
}
export function denseCrosshatch() {
  let dense = 'g';
  for (let row = 0; row < 120; row++) dense += charge(84) + (row % 2 ? 'h' : 'l') + (row < 119 ? 'fk' : '');
  dense += charge(119) + 'fj';
  for (let column = 0; column < 169; column++) dense += charge(60) + (column % 2 ? 'j' : 'k') + (column < 168 ? 'fl' : '');
  return dense + charge(42) + 'h' + charge(30) + 'jg';
}
