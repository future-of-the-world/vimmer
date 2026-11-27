# Vimmerscript

Vimmerscript describes a movable picture in a single line of text: how the pen moves, when it leaves ink, and which parts of the path repeat. Vimmer is its visual interpreter. Paste a Vimmerscript line into Vimmer and it draws the picture.

These are working design notes, not a released specification. See the [implementation notes](implementation.md) for what the prototype accepts today.

## Source and compiled files

**Vimmerscript (`.vms`)** is editable text. Paste its contents into Vimmer to replay the drawing. **VimmerAssembly (`.vma`)** is a compiled binary still picture. It stores the resulting dots and strokes, not the original commands, their order, or their timing.

With [`vimmer` installed](../build/README.md), you can format and compile a script without opening a window:

```sh
dir=$(mktemp -d)
printf '%s\n' 'kljh' > "$dir/square.vms"
vimmer vms fmt "$dir/square.vms"
vimmer vms compile "$dir/square.vms" "$dir/square.vma"
vimmer vma dump "$dir/square.vma"
vimmer vma decompile "$dir/square.vma" "$dir/redrawn.vms"
```

The compiler starts at the origin on an empty canvas. Plain moves like `kljh` are complete scripts. For example, `kljh` and `lkhj` trace the same square in opposite directions and compile to identical bytes. `vma decompile` generates a new script and verifies that it redraws the same geometry. `vma dump` prints one pair of endpoints per line (`x1 y1 x2 y2`, in half-cells); it does not reconstruct the script. Keep the `.vms` if you want to edit or replay it. Generated `.vma` files are ignored by Git.

## Language controls

| Controls | Role |
| --- | --- |
| `a`, `s`, `d`, `f` | Adjust the movement counter. |
| `g` | Start a cycle. Inside a cycle, `g` with a pending counter or ink reversal opens a nested cycle; otherwise it closes the current cycle. Closing the outer cycle plays it. |
| `h`, `j`, `k`, `l` | Move left, down, up, or right. Group perpendicular directions, as in `(kl)`, for a diagonal. |
| `'` | Reverse ink for the next move or cycle only. Use `'g` to apply the reversal to a cycle. |

Only the straight apostrophe (`'`) is a command; typographic quotes are not.

## Language versus interpreter

Vimmerscript describes movement and drawing, not how the interpreter presents them. In Vimmer, `c` interrupts movement. Interruption is a live interpreter control: `c` is invalid in pasted text.

Vimmer already serves as its own guide: each control is shown in the interface, so players can discover what it does there.

## Decisions before release

- Define what a script assumes about the starting position, counter, ink state, and terrain.
- Decide how incomplete groups and unmatched repeat boundaries should behave.
- Decide whether copied text preserves the intended movement or the path actually drawn when terrain blocks a move.
