# Vimmerscript

Vimmerscript is a scripting language for movement and drawing. A program is a control sequence built from a single QWERTY row: `asdfghjkl;`. The apostrophe (`'`) is reserved and has no assigned meaning. Vimmer is the first application; the language is the project’s core idea.

These are working design notes, not a released specification or a guide to playing Vimmer. The home-row constraint is the design target. The [implementation baseline](implementation.md) records what the repository does today, including syntax outside that row.

## Decisions before release

1. **Define what the home-row constraint covers.** Is it the alphabet for stored source as well as for physical input? In particular, decide whether whitespace is allowed as formatting and whether a keyboard chord is part of the language or only an input gesture.
2. **Account for existing off-row operations.** The prototype uses `u` and `p` for repeat boundaries, `c` for interruption, `r` for animation selection, and parentheses for a diagonal in text. Decide which of these belong in the language, which belong to the host, and how to express the ones that stay without extending the alphabet.
3. **Define the execution contract.** Decide what a script assumes about starting distance, pen state, recording state, and terrain. Specify how incomplete recordings and unmatched repeat boundaries behave, and whether program cancellation is source syntax or a live control.
4. **Define what copy and replay preserve.** Decide whether exported text represents movement intent, the result after collision handling, or a sequence intended to reproduce a path from a defined starting state. Use shared keyboard/text tests to pin down whichever guarantees we choose.
