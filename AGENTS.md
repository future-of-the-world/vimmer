# Project rules

## Communication

- Keep responses short. Share only a small amount of information per turn, without long reports or unnecessary explanations.
- Keep the proposed scope to the user's request. If you mention optional improvements, separate them from the plan and leave them out unless explicitly requested.
- Never use the word “ideally.” An ideal is unreachable by definition, and presenting a required result as an ideal gives us permission not to achieve it.
- Work with reality: define the required result, identify actual constraints and take concrete steps to achieve it. If something is impossible, explain why. Do not turn requirements into aspirations.

## Attention and autonomous decision-making

- Treat human attention as scarce. The user defines requirements and direction. The agent owns investigation, implementation and verification.
- Once authorized, continue within the approved scope until you reach a justified decision. Do not ask for approval at each experiment. Escalate only when a decision requires changing a fundamental requirement, accepting a significant tradeoff or exceeding authorization.
- Preserve important findings for future work. Unless the user asks for details, skip intermediate experiments and report only meaningful decision checkpoints:
  - **Start** — the problem and the required result.
  - **Accept** — what worked, the evidence and what changes for the user.
  - **Change direction** — why the current approach falls short and what replaces it.
  - **Reject** — what failed and the decisive reason.
- Make each conclusion understandable without rereading the conversation or repeating the investigation. Prefer a short before-and-after comparison to a technical narrative.

## Naming

- Name files, directories, modules and symbols for what they do or represent. Do not use vague catch-all names such as `core`, `utils`, `common`, `helpers`, `domain`, `misc` or `shared`. Split unrelated responsibilities instead of collecting them under a generic label. Keep externally defined names and precise technical terms (for example, a DNS domain).

## Approval

- Read screenshots the user provides before explaining what you understand they want; no approval is needed to read those screenshots. Then explain your understanding and wait for explicit approval. Do not inspect other files, run commands, or make changes for the request until approved. If the approval also changes the scope, confirm the revised scope before proceeding.
- Once approved, complete the smallest sufficient change autonomously. Make implementation decisions, run checks, and finish the approved work without asking at each step. Respect explicit limits such as read-only investigation.
- Preserve existing UI and behavior outside the requested change. Approval of a goal is not permission to invent new controls, copy, or workflows. If a new product decision is necessary, ask about that specific decision before implementing it.
- A standalone request to rebuild and restart or relaunch Vimmer is explicit approval to build and relaunch the app, including taking desktop focus.
- A standalone “Launch the web” request is explicit approval to start the local web build and open it in a browser, including taking desktop focus.
- A standalone request to deploy to `vimmer.dev` (testnet) or `vimmer.fun` (mainnet) is explicit approval to build, deploy and verify that environment’s unified site and preview Worker. Publish mainnet only on an explicit mainnet request, never as part of other work.
- Proceed without asking again for these standalone requests. If the request includes any other work, follow the normal approval rule.
- Approval for a CLI change includes local reinstallation unless the user says otherwise. Once the change passes the relevant checks and is merged into `master`, rebuild, reinstall and verify the local `vimmer` CLI without asking again.
- Approval for a web change includes testnet deployment unless the user says otherwise. Once checks pass and the change is merged into `master`, build, deploy and verify the unified site with `bin/deploy --environment testnet`. Home, Tour, Canvas, Gallery (`/gallery`), status and the gallery APIs share `vimmer.dev`. The same release publishes `preview.vimmer.dev` for NFT images. `deploy/origins.json` defines both hosts per environment (`vimmer.fun` and `preview.vimmer.fun` on mainnet). If the target is unclear or checks fail, stop and report the issue.

## Vimmerscript drawings

- Use `assets/vimmy.svg` as the visual reference for Vimmy drawings: keep the round charcoal body, pale oval eyes with dark pupils, and small curved smile recognizable.
- For JPEG/PNG-to-Vimmerscript conversions, use the built-in `vimmer convert` command instead of writing a custom conversion script. Check `vimmer convert --help` for options. For example, `vimmer convert input.png output.vms --fit 128x128` preserves the aspect ratio and centers the drawing within a 128×128-cell bounding box.
- Use `.vms` for editable Vimmerscript source and `.vma` for compiled VimmerAssembly still pictures. Generated `.vma` files are ignored by Git.
- Return drawings as plain, paste-ready Vimmerscript in chat by default. Create draft files or previews only when explicitly requested. A request to create a file is not permission to commit it; commit drafts or previews only when explicitly requested.

## Zero-doc principle

- Keep `README.md` a short introduction for people and this file a working agreement for agents. Do not add standalone manuals, guides, reference pages, or benchmark write-ups. Never change either file unless explicitly requested. Keep CLI help, source comments, tests, and legal notices with the code they describe.
- Start with the surface the user is asking about: `src/cli.rs` dispatches native commands, `src/main.rs` starts the app, `crates/vimmer-script/src/` implements the drawing language, and `web/` contains the site. Follow the command or symbol into its implementation rather than inferring behavior from its name.
- Verify answers against the current checkout. Compare CLI claims with the matching build’s `--help` and `tests/cli.rs`; use nearby tests for other behavior. Cite the relevant paths or tests in your answer. For past behavior, distinguish what happened then from what runs today. When explaining a decision, cite the commit that introduced it and distinguish recorded intent from inference. If the reason was not recorded, say so.

## Testing without interrupting desktop focus

- Prefer background-safe checks for routine validation: `./bin/check` for desktop Rust, `npm --prefix tools/browser test` for browser tooling, and `npm --prefix tools/browser run check` or `npm --prefix tools/browser run check:pen` against the locally served web build. The live browser checks default to headless Chrome, Playwright Firefox, and Playwright WebKit; pass `-- chrome` to limit a run to Chrome.
- Except for the standalone launch requests described under Approval, get explicit approval before launching anything that can take desktop focus, including headed browsers (`VIMMER_HEADLESS=0`), real Safari or stock Firefox WebDriver sessions, foreground benchmarks, and native app, screenshot, or `--smoke-*` runs. Native `--smoke-ink-offscreen` still creates a window. Approval to run tests in general is not approval to open windows. If a window is required and the user's desktop must stay undisturbed, use a separate graphical session or dedicated test machine.

## Contract release order

- Approval is by compiled code hash. `ton/protocol/contract-releases.mjs` is the only place a hash is written; the CLI, the gallery and the JS plans compile or embed it, and each refuses a Validator hash missing there ("Unexpected validator release", "Unexpected validator code hash").
- After any contract change, recompile affected contracts and compare code hashes. Include changed release pins and compatible implementations in the same change, even if the code may never go on-chain. Never remove earlier approvals automatically. For a changed Validator, append an `implementations` entry with the appropriate compatibility flags and update `deploymentHashes.validator` before building release artifacts.
- Treat a changed gallery hash or approval list as a web change. Run `npm --prefix ton test` and `./bin/check`. After merge, rebuild and reinstall the affected CLI, then rebuild and publish the unified testnet site and preview Worker, even without a planned on-chain release. Use the collection’s separate discovery and monitoring D1 databases (`--discovery-db` and `--monitoring-db`).
- Before any testnet deployment or upgrade, verify the live `vimmer.dev/gallery` bundle and Workers accept both the current and proposed implementations. Check the staged hash (for example `validatorCodeHash`), the published approval list and live monitoring. If compatibility is unverified, stop. A stale gallery rejects an upgraded Validator and closes minting, status and monitoring.
- Contract changes do not authorize on-chain transactions. Only after explicit approval and successful verification may you deploy or upgrade. For a Validator upgrade, run `vimmer collection NAME upgrade validator` per approved testnet collection. Controller, Pricing and the Item templates stay as deployed; the replacement deploys its own workers, and the previous Validator keeps 0.04 GRAM.
- After each switch, verify the live code hash, minting availability and monitoring before continuing. Mainnet publication requires an explicit request and a separate release plan: the mainnet gallery requires an exact staged hash, not the testnet approval list.

## Git

- `master` is the main branch. Keep its checkout clean and use it only to integrate completed work. Never edit files or make development commits directly on `master`.
- Start each change on its own branch in a separate Git worktree. Keep the worktree until the change is merged.
- Make small, focused commits. Stage only the files needed for each commit and review `git diff --cached` before committing.
- Every commit must have a subject and a body, including small and mechanical changes. State in the body what prompted the change and why this approach was chosen, even if that repeats the subject. Record known constraints or rejected alternatives that influenced the decision. Do not invent a rationale.
- Merge only by fast-forward. If `master` has advanced, rebase in the change worktree, resolve conflicts there, and rerun the relevant checks before merging.
- Push every commit to `origin` immediately after merging it into `master`.
- Never commit machine-local files, secrets, build artifacts, temporary screenshots, debug output, or scratch notes. Use an ignored directory such as `local/`, `artifacts/`, or `screenshots/`, or keep the files outside the repository. Add a narrow ignore rule when needed; do not force-add local output.

From the `master` checkout, start a change:

```sh
mkdir -p ../vimmer-worktrees
git worktree add -b feat/example ../vimmer-worktrees/example master
```

After committing and checking the change in its worktree, integrate it from `master`:

```sh
git merge --ff-only feat/example
git push origin master
git worktree remove ../vimmer-worktrees/example
git branch -d feat/example
```
