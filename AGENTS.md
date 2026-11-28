# Project rules

## Approval

- Read screenshots the user provides before explaining what you understand they want; no approval is needed to read those screenshots. Then explain your understanding and wait for explicit approval. Do not inspect other files, run commands, or make changes for the request until approved. If the approval also changes the scope, confirm the revised scope before proceeding.
- A standalone request to rebuild and restart or relaunch Vimmer is explicit approval to build and relaunch the app, including taking desktop focus.
- A standalone “Launch the web” request is explicit approval to start the local web build and open it in a browser, including taking desktop focus.
- Proceed without asking again for these standalone requests. If the request includes any other work, follow the normal approval rule.

## Vimmerscript drawings

- Use `assets/vimmy.svg` as the visual reference for Vimmy drawings: keep the round charcoal body, pale oval eyes with dark pupils, and small curved smile recognizable.
- For JPEG/PNG-to-Vimmerscript conversions, use the built-in `vimmer convert` command instead of writing a custom conversion script. Check `vimmer convert --help` for options. For example, `vimmer convert input.png output.vms --fit 128x128` preserves the aspect ratio and centers the drawing within a 128×128-cell bounding box.
- Use `.vms` for editable Vimmerscript source and `.vma` for compiled VimmerAssembly still pictures. Generated `.vma` files are ignored by Git.
- Return drawings as plain, paste-ready Vimmerscript in chat by default. Create draft files or previews only when explicitly requested. A request to create a file is not permission to commit it; commit drafts or previews only when explicitly requested.

## Documentation

- Never create or update project documentation unless the user explicitly requests it. This includes README files, guides, and other documentation files. A request to change code or tooling is not permission to write documentation.

## Testing without interrupting desktop focus

- Prefer background-safe checks for routine validation: `./bin/check` for desktop Rust, `npm --prefix tools/browser test` for browser tooling, and `npm --prefix tools/browser run check` or `npm --prefix tools/browser run check:pen` against the locally served web build. The live browser checks default to headless Chrome, Playwright Firefox, and Playwright WebKit; pass `-- chrome` to limit a run to Chrome.
- Except for the standalone launch requests described under Approval, get explicit approval before launching anything that can take desktop focus, including headed browsers (`VIMMER_HEADLESS=0`), real Safari or stock Firefox WebDriver sessions, foreground benchmarks, and native app, screenshot, or `--smoke-*` runs. Native `--smoke-ink-offscreen` still creates a window. Approval to run tests in general is not approval to open windows. If a window is required and the user's desktop must stay undisturbed, use a separate graphical session or dedicated test machine.

## Git

- `master` is the main branch. Keep its checkout clean and use it only to integrate completed work. Never edit files or make development commits directly on `master`.
- Start each change on its own branch in a separate Git worktree. Keep the worktree until the change is merged.
- Make small, focused commits. Stage only the files needed for each commit and review `git diff --cached` before committing.
- Merge only by fast-forward. If `master` has advanced, rebase in the change worktree, resolve conflicts there, and rerun the relevant checks before merging.
- Never commit machine-local files, secrets, build artifacts, temporary screenshots, debug output, or scratch notes. Use an ignored directory such as `local/`, `artifacts/`, or `screenshots/`, or keep the files outside the repository. Add a narrow ignore rule when needed; do not force-add local output.

From the `master` checkout, start a change:

```sh
mkdir -p ../vimmer-worktrees
git worktree add -b feat/example ../vimmer-worktrees/example master
```

After committing and checking the change in its worktree, integrate it from `master`:

```sh
git merge --ff-only feat/example
git worktree remove ../vimmer-worktrees/example
git branch -d feat/example
```
