# Current Vimmerscript implementation

This is a snapshot of the Vimmer prototype, separate from the [language design notes](README.md).

## Picture commands accepted today

| Text | Implemented meaning |
| --- | --- |
| `a`, `s`, `d` | Add 1, 3, or 5 cells to the next distance, capped at 999 cells. |
| `f` | Subtract half a cell, down to a minimum of half a cell. The default distance is one cell. |
| `h`, `j`, `k`, `l` | Move left, down, up, or right. Ungrouped direction letters are separate movement commands. |
| `;` | Reverse ink for the next movement or cycle, relative to the enclosing ink state. |
| `g` | Start a cycle, using the current distance rounded up as its repeat count. Inside a recording, a pending counter or ink reversal opens a nested cycle if there is capacity; otherwise `g` closes the innermost cycle. Closing the outer cycle plays the batch as one Vimmer move. |
| `(kl)` | One diagonal move. A group must contain exactly two perpendicular directions, in either order. |

For example, `gagllgg` records an outer cycle (`g`), opens a two-pass nested cycle (`ag`), records two right moves (`ll`), closes the nested cycle (`g`), then plays the batch (`g`). Use `;g` to open a cycle with reversed ink.

`u` and `p` are not cycle delimiters. Neither is valid text. Pressing `c` live interrupts the interpreter; including `c` in a script rejects the entire paste.

## Parser behavior

The parser strips ASCII spaces, tabs, carriage returns, and line feeds before interpreting the text. It rejects uppercase letters, apostrophes, malformed groups, unknown characters, and inputs over 1 MiB. It validates the whole input before queueing any commands. That is syntax validation, not a guarantee that all commands will run: behavior depends on live state and terrain. End of input does not implicitly stop recording.

## How input reaches the engine

- [`src/main.rs`](../../src/main.rs) and [`src/input.rs`](../../src/input.rs) adapt physical controls. Overlapping direction presses can resolve to one diagonal; adjacent letters in text have no corresponding timing.
- [`src/command.rs`](../../src/command.rs) parses and formats text. The physical, pointer, and text paths share the resolved input passed to movement.
- [`src/buffer.rs`](../../src/buffer.rs) handles clipboard transport and feeds parsed commands to the movement engine. Pasted commands wait for an active move or replay before dispatch.
- [`src/motion.rs`](../../src/motion.rs) owns distances, terrain-aware movement, pen state, recording, and replay. It stores repeat bodies without expanding them for each iteration.
- [`src/buffer_tests.rs`](../../src/buffer_tests.rs) exercises clipboard behavior and compares physical and text input for shared semantics. Parser and replay tests also live alongside their implementations.
