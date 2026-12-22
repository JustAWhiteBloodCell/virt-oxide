---
inclusion: always
---

# How to work (W)

| ID | Rule | Check |
| --- | --- | --- |
| W1 | Check before answering. Read the code, the docs, the logs and what Will has already said first, and say plainly when something hasn't been checked. | None |
| W2 | When something breaks, find the cause with read-only checks before suggesting a fix. Never present a guess as the cause or as a fix. If something is a guess, say so and say what would confirm it. | Model: a commit message that states a cause the diff and tests don't show |
| W3 | Do only what was asked. No extra settings, duplicate menu items, notes, repairs or features nobody requested. | Model |
| W4 | Fix the cause going forward. A one-off mistake that hit one VM is fixed by hand once; it doesn't become a permanent repair feature. | Model |
| W5 | Exercise a change for real before calling it done. Every commit that touches `crates/` carries an `Exercised:` trailer saying what was run (test names, real stack, which host) and what wasn't tried. | Script: trailer present. Model: the trailer matches the tests in the diff |
| W6 | Will has virt-oxide installed and uses it. Give fixes as steps in virt-oxide, or a complete XML block for its XML editor. Use shell commands only when the app can't do it, and say what each one does and changes. | None |
| W7 | Never ask a host to lower its security to make something work (turning off seccomp, a `setfacl` on a home folder, loosening AppArmor or SELinux). Find the narrow fix (H2). | Model |
| W8 | Local work on Will's machines runs on vm-reverse-engineering, never on the framework/MINIX dev box. | None |
| W9 | Push straight to `main`, no pull requests. A meaningful feature is pushed first; once CI has passed on that commit it gets the next whole-number version with `packaging/release.sh cut`, which refuses a commit CI hasn't passed (see CONTRIBUTING.md). Agents never create or push a tag; Will tags versions himself. | Model |
| W10 | Never add or change rules in `AGENTS.md`, `CLAUDE.md` or `docs/steering/` unless Will asks for that change in the repo. A rule Will gives for "your instructions" goes in the project instructions. A steering change is its own commit: subject starts `Steering:`, a `Requested:` trailer quotes Will's ask, and it touches nothing else. | Script: shape of the commit. Model: the change matches the quoted ask. |

`Exercised:` example:

```
Exercised: tests/console.rs, real stack on Ubuntu 24.04 in CI.
  Not tried on a real desktop.
```
