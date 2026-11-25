# Current Vimmerscript implementation

This is a snapshot of the Vimmer prototype, separate from the [language design notes](README.md). The current parser accepts both picture commands and two Vimmer UI controls.

## Picture commands accepted today

| Text | Implemented meaning |
| --- | --- |
| `a`, `s`, `d` | Add 1, 3, or 5 cells to the next distance, capped at 999 cells. |
| `f` | Subtract half a cell, down to a minimum of half a cell. The default distance is one cell. |
| `h`, `j`, `k`, `l` | Move left, down, up, or right. Ungrouped direction letters are separate movement commands. |
| `;` | Toggle whether movement leaves ink. Inside a recording, the toggle becomes a recorded action. |
| `g` | Toggle recording. Stopping plays the recorded batch; constituent legs are not counted as separate Vimmer moves. |
| `u`, `p` | Open or close a repeat cycle inside a recording. Opening takes the current distance rounded up as the repeat count and resets the distance to one cell. Cycles can nest; stopping a recording closes still-open cycles. Outside recording these commands do nothing; an unmatched close also does nothing. |
| `(kl)` | One diagonal move. A group must contain exactly two perpendicular directions, in either order. |

## Vimmer UI controls also accepted in text today

| Text | Implemented meaning |
| --- | --- |
| `c` | Interrupt when dispatched and discard any remaining pasted commands. Live interruption can also cancel in-flight input. |
| `r` | Select an animation mode for the next move, batch, or cycle. |

These controls are not part of the Vimmerscript language design, even though the prototype accepts them in pasted text.

## Parser behavior

The parser strips ASCII spaces, tabs, carriage returns, and line feeds before interpreting the text. It rejects uppercase letters, apostrophes, malformed groups, unknown characters, and inputs over 1 MiB. It validates the whole input before queueing any commands. That is syntax validation, not a guarantee that all commands will run: behavior depends on live state and terrain. End of input does not implicitly stop recording.

## How input reaches the engine

- [`src/main.rs`](../../src/main.rs) and [`src/input.rs`](../../src/input.rs) adapt physical controls. Overlapping direction presses can resolve to one diagonal; adjacent letters in text have no corresponding timing.
- [`src/command.rs`](../../src/command.rs) parses and formats text. The physical, pointer, and text paths share the resolved input passed to movement.
- [`src/buffer.rs`](../../src/buffer.rs) handles clipboard transport and feeds parsed commands to the movement engine. Pasted commands wait for an active move or replay before dispatch.
- [`src/motion.rs`](../../src/motion.rs) owns distances, terrain-aware movement, pen state, recording, and replay. It stores repeat bodies without expanding them for each iteration.
- [`src/buffer_tests.rs`](../../src/buffer_tests.rs) exercises clipboard behavior and compares physical and text input for shared semantics. Parser and replay tests also live alongside their implementations.
