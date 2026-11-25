# Vimmerscript

Vimmerscript describes a movable picture in a single line of text: how the pen moves, when it leaves ink, and which parts of the path repeat. Vimmer is its visual interpreter. Paste a Vimmerscript line into Vimmer and it draws the picture.

These are working design notes, not a released specification. See the [implementation notes](implementation.md) for what the prototype accepts today.

## Language controls

| Controls | Role |
| --- | --- |
| `a`, `s`, `d`, `f` | Adjust the movement counter. |
| `g` | Group a sequence into a single movement. The first `g` starts the group; the second runs it. |
| `h`, `j`, `k`, `l` | Move left, down, up, or right. Group perpendicular directions, as in `(kl)`, for a diagonal. |
| `u`, `p` | Open and close a repeat cycle within a group. |
| `;` | Switch ink on or off. This behavior may change before release. |

The apostrophe (`'`) is reserved and has no assigned meaning.

## Language versus interpreter

Vimmerscript describes movement and drawing, not how the interpreter presents them. In Vimmer, `c` interrupts movement and `r` switches animation. Interruption and animation settings are interpreter controls, not part of the picture. Animation controls belong in applications with a UI.

Vimmer already serves as its own guide: each control is shown in the interface, so players can discover what it does there.

## Decisions before release

- Define what a script assumes about the starting position, counter, ink state, and terrain.
- Decide how incomplete groups and unmatched repeat boundaries should behave.
- Decide whether copied text preserves the intended movement or the path actually drawn when terrain blocks a move.
