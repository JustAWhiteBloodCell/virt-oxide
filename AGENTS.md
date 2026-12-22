# virt-oxide

A Rust/GPUI libvirt manager that should feel like VMware Workstation and
cover more of libvirt than virt-manager.

## Steering

Every change is reviewed against [docs/steering/](docs/steering/README.md)
before it is pushed. Read it before you change anything:

- [product.md](docs/steering/product.md): what virt-oxide is and who it's for
- [tech.md](docs/steering/tech.md): stack, checks, the real stack, machines
- [structure.md](docs/steering/structure.md): where code goes
- [working.md](docs/steering/working.md): how to work (W)
- [testing.md](docs/steering/testing.md): the test suite is the harness (T)
- [reference-products.md](docs/steering/reference-products.md): matching VMware and virt-manager (R)
- [ui-writing.md](docs/steering/ui-writing.md): UI text (U)
- [ui-behaviour.md](docs/steering/ui-behaviour.md): UI behaviour and GPUI traps (B)
- [host-security.md](docs/steering/host-security.md): host defaults and security (H)
- [regressions.md](docs/steering/regressions.md): every complaint and its test

## Before you push

Once per clone, turn on the pre-push review (the test suite fails until you do):

```
git config core.hooksPath .githooks
```

Then:

```
cargo fmt --all
cargo clippy -q --workspace --all-features --all-targets -- -D warnings
cargo test -q --workspace --all-features --no-fail-fast
scripts/review
```

## Git

Push straight to `main`; no pull requests. A meaningful feature gets the next
whole-number version with `packaging/release.sh cut` once CI has passed on
its pushed commit (see "Versions and releases" in CONTRIBUTING.md). Never
create or push tags.
