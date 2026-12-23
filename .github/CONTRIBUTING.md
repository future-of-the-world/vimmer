# Contributing

- Changes land on `master` through fast-forward merges of focused branches, one
  topic per branch. Every commit has a subject and a body that says what
  prompted the change and why this approach was chosen.
- Before asking for a merge, run `./bin/check`, `npm --prefix ton test` and
  `npm --prefix tools/browser test`. The browser checks against a served build
  are described in `AGENTS.md`.
- The source and tests are the documentation. For a behavior question, start at
  `src/cli.rs`, `crates/vimmer-script/src/` or `web/`, and cite the test that
  shows the answer.
- `AGENTS.md` records the working rules for branches, commits, checks and what
  stays out of the repository. It is written for agents and applies to people
  too.
- Security issues follow `SECURITY.md`, not a public issue or pull request.
