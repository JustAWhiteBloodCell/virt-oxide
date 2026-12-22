# Steering

The rules every change to virt-oxide is reviewed against. They are plain
Markdown so any person, agent or tool can read them; nothing here is specific
to one tool.

Steering is input to a review step, not something anyone is trusted to
remember. `scripts/review` checks every push against it: a pre-push hook runs
it before the push, and CI runs it again after every push to `main`. See
"How the review runs" below.

## Files

| File | Loaded for | Holds |
| --- | --- | --- |
| [product.md](product.md) | every change | What virt-oxide is and who it's for |
| [tech.md](tech.md) | every change | Stack, checks, the real stack, machines |
| [structure.md](structure.md) | every change | Where code goes |
| [working.md](working.md) | every change | W: how to work |
| [testing.md](testing.md) | every change | T: the test suite is the harness |
| [reference-products.md](reference-products.md) | every change | R: matching VMware and virt-manager |
| [ui-writing.md](ui-writing.md) | `crates/vo-ui/**`, `crates/vo-core/**`, `docs/**` | U: how UI text reads |
| [ui-behaviour.md](ui-behaviour.md) | `crates/vo-ui/**` | B: how the UI behaves, GPUI traps |
| [host-security.md](host-security.md) | `crates/vo-core/**`, `crates/vo-libvirt/**`, `crates/vo-model/**`, `packaging/**`, `docs/**` | H: host defaults and security |
| [regressions.md](regressions.md) | every change | Every complaint and its test |
| [review.md](review.md) | the reviewer only | How the model review reads a diff and reports |

## Format

The front matter follows [Kiro's steering format](https://kiro.dev/docs/steering/),
so the review loads only the files that apply to the changed paths:

```
---
inclusion: always            # every change
---

---
inclusion: fileMatch
fileMatchPattern: ["crates/vo-ui/**", "docs/**"]
---
```

[AGENTS.md](../../AGENTS.md) (the [agents.md](https://agents.md/) format)
points here. A Kiro user can link `.kiro/steering` to this folder.

Each rule has an ID (W3, U1, ...) and says how it is checked:

- **Test**: a cargo test fails. Most live in `crates/virt-oxide/tests/steering.rs`.
- **Script**: `scripts/review` refuses the diff.
- **Model**: the model review flags it.
- **None**: it's about how an agent talks to Will, which no diff shows.

## Changing the steering

Only when Will asks for that change in the repo (W10). A rule Will gives for
"your instructions" goes in the project instructions, not here. A steering
change is its own commit, with a subject starting `Steering:` and a
`Requested:` trailer quoting Will's ask. `scripts/review` refuses any other
commit that touches `AGENTS.md`, `CLAUDE.md` or this folder.

## How the review runs

`scripts/review` reviews every commit between `origin/main` and `HEAD`.

1. **Mechanical checks** (no network): `cargo fmt --check`, then diff checks
   (see each rule). `crates/virt-oxide/tests/steering.rs` checks the whole
   tree as part of the normal test suite.
2. **Model review**: the script sends [review.md](review.md), the steering
   files that match the changed paths, the commit messages and the diff to
   the reviewer in `VO_REVIEWER` (default `claude -p`). Any `BLOCK` finding
   fails the review. With no signed-in reviewer, the script says the model
   review was skipped, and CI's review still runs.

| Where | Runs | On a finding |
| --- | --- | --- |
| `.githooks/pre-push` | both stages | the push is refused |
| CI `test` job | mechanical checks and `steering.rs` | the commit fails CI |
| CI `steering-review` job | both stages | an issue "Steering review: <commit>" is opened |

The hook is on once `git config core.hooksPath .githooks` is set;
`steering.rs` fails in any checkout where it isn't.
