# Project rules

## Approval

- Before starting a user request, explain what you understand the user wants and wait for their explicit approval. Do not inspect files, run commands, or make changes for the request until approved. If the approval also changes the scope, confirm the revised scope before proceeding.

## Documentation

- Never create or update project documentation unless the user explicitly requests it. This includes README files, guides, and other documentation files. A request to change code or tooling is not permission to write documentation.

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
