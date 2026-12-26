# Contributing to virt-oxide

Bug reports and pull requests are welcome. Open an
[issue](https://github.com/justawhitebloodcell/virt-oxide/issues) for a bug,
with what you did, what you expected and what happened instead. A screenshot
helps for anything visual.

## Building

See [Build it yourself](README.md#build-it-yourself) in the README for the system packages. Then:

```sh
cargo run -p virt-oxide -- --demo    # demo hosts, no libvirt needed
cargo run -p virt-oxide              # your real hosts
```

## The test suite is the harness

Every feature has tests, and every reported problem gets a regression test
that would have caught it, written and seen failing **before** the fix. Name
tests after what the user expects (`typing_keeps_the_console_grabbed`), not
the bug. Never delete or weaken an existing test to get green.
[docs/steering/regressions.md](docs/steering/regressions.md) lists every
complaint so far and the test that covers it, and
[docs/steering/](docs/steering/README.md) has the rules every change is
reviewed against.

Once per clone, turn on the pre-push review:

```sh
git config core.hooksPath .githooks
```

Before you push, run:

```sh
cargo fmt --all
cargo clippy -q --workspace --all-features --all-targets -- -D warnings
cargo test -q --workspace --all-features --no-fail-fast
scripts/review
```

How things are tested:

- Logic has plain unit tests and [insta](https://insta.rs) snapshots.
- `vo-libvirt`'s contract test runs against both the in-memory fake and
  libvirt's built-in `test:///default` driver (no daemon, no root).
- Every view has screenshot tests in `crates/vo-ui/tests/`. They render with
  GPUI's headless renderer on Mesa's lavapipe (software Vulkan), so they need
  no display or GPU and give the same pixels on every machine.
- Interaction bugs get a GPUI test that drives the real view: find elements
  with `debug_selector` and `cx.debug_bounds(id)`, then simulate clicks, mouse
  moves, keystrokes or resizes.

### Screenshot tests

To add a screen:

1. Write its state as a fixture.
2. Write a screenshot test with `vo_snap::assert_snapshot!`. It fails with
   "no approved snapshot" and writes `<name>.new.png`.
3. Build the view until the `.new.png` looks right.
4. Accept it with `UPDATE_SNAPSHOTS=1 cargo test -p vo-ui` and commit the PNG.

When a view changes by accident, the test fails and writes `<name>.new.png`
and `<name>.diff.png` (changed pixels in red) next to the baseline. Look at
every changed PNG before accepting it. After accepting, delete the leftover
`*.new.png` and `*.diff.png` files and restore `connect_dialog_*.png` with
`git checkout` (they re-encode spuriously).

## How the code is laid out

| Crate | Purpose |
| --- | --- |
| `vo-model` | Typed, lossless view over domain XML. Unknown settings survive a round trip. |
| `vo-core` | View models and change planners (BIOS to UEFI, Summary rows, Library). No GUI. |
| `vo-libvirt` | `Hypervisor` trait, libvirt backend (`virt` crate) and an in-memory fake. |
| `vo-snap` | Screenshot tests for GPUI views. |
| `vo-vnc` | Small VNC (RFB 3.8) client for VM consoles, plus a fake VNC desktop for tests and demo mode. |
| `vo-spice` | Small SPICE client for VM consoles (wire types and image codecs from the Apache-2.0 `shakenfist-spice-*` crates), plus a fake SPICE server for tests. |
| `vo-ui` | GPUI views. |
| `virt-oxide` | The binary. |

Each libvirt host gets its own worker thread that owns the connection, so the
UI never waits on libvirt.

## Documentation

- `README.md`: what virt-oxide is, installing it, the first few minutes.
- `docs/guide.md`: every part of the app.
- `docs/wiki/`: the [wiki](https://github.com/justawhitebloodcell/virt-oxide/wiki)
  (host setup, coming from VMware, GPU passthrough, troubleshooting, FAQ).
  The `wiki` workflow publishes it on every push to `main`, so edit it here,
  not on GitHub. `cargo test -p virt-oxide --test wiki` checks its links. See
  [Editing this wiki](docs/wiki/Editing-this-wiki.md).

## Packaging

`packaging/rpm/build.sh` builds a Fedora RPM with every crate vendored, so
`rpmbuild` itself needs no network (the same sources work on Copr;
`build.sh --srpm` makes just the source RPM, which is what
[Copr](#copr-maintainer) runs). CI builds only the AppImage for now, as the
`appimage` artifact.

## Versions and releases

Versions are whole numbers: v1, v2, v3. Each meaningful feature change gets
the next one. Fixes, tests, docs and refactoring on their own don't.

Once the feature is committed and its tests pass, push it on top of the
latest `main`, and wait for CI to pass on that commit:

```sh
git pull --rebase origin main
git push origin HEAD:main
# ...CI passes on GitHub, the real-host and session jobs included...
packaging/release.sh cut "Shared folders can be renamed from their row."
```

`cut` asks GitHub (with `gh`) how CI went on the commit it would number, and
refuses while CI hasn't run there, is still running or failed. A number
means the real hosts took it, not just the fakes.

That takes the next number, sets it everywhere it's written (`Cargo.toml`,
`Cargo.lock`, the RPM spec, the metainfo and `CHANGELOG.md`, with your line as
the entry), commits, and pushes `main` along with your feature's commits.
Write the line for users: what they can do now. If someone else pushed first,
it undoes its own commit and asks you to run the two commands again.

Cargo needs three numbers, so v7 is `7.0.0` there; everything people see says
7.

### Tagging and releasing (maintainer)

The button pushes tags with a token of yours kept in the `RELEASE_TOKEN`
secret. GitHub won't let the workflow's own token (GITHUB_TOKEN) tag a commit
whose workflow files differ from `main`'s, and a tag that token pushes starts
no workflows. To set it up once:

1. On GitHub, **Settings > Developer settings > Personal access tokens >
   Fine-grained tokens > Generate new token**. Name it `virt-oxide releases`,
   give it an expiry, and under **Repository access** pick **Only select
   repositories** and `virt-oxide`.
2. Under **Permissions**, set **Contents** and **Workflows** to **Read and
   write** (Metadata read-only is added by itself). Nothing else.
3. Copy the token. In the repository, **Settings > Secrets and variables >
   Actions > New repository secret**, name it `RELEASE_TOKEN` and paste it.

If it leaks, whoever has it can push to any branch or tag of this repository,
including workflow files (and through those run code with the repository's
secrets), and make or delete releases. It can't touch settings, secrets,
other repositories or your account. Revoke it on the same page, and make a
new one when it expires; the button says so if the secret is missing.

1. Open [Tag versions](https://github.com/justawhitebloodcell/virt-oxide/actions/workflows/release.yml),
   press **Run workflow** and run it on `main`.
2. It runs all of CI on `main` as it is then. If that passes, it tags every
   version that has no tag yet and makes a **draft** release of the newest
   one, with the packages and their checksums.
3. Read the draft on the
   [Releases page](https://github.com/justawhitebloodcell/virt-oxide/releases),
   try a download, and press **Publish release**.

If CI fails, nothing is tagged. Re-run a flaky job; for a real fault, fix it on
`main` and press the button again. The newest version is tagged where `main`
is, so it includes fixes made after it was cut. Never move or reuse a tag.
Pushing a `v<number>` tag by hand makes its draft the same way, if it is the
newest version tagged. Push more than three tags at once and GitHub starts no
workflow for any of them, so push the newest on its own.

### Copr (maintainer)

[Copr](https://copr.fedorainfracloud.org/coprs/whitebloodcell/virt-oxide/) builds the RPM for Fedora whenever a
version is tagged, and `dnf` updates everyone who enabled the project. It
clones the repository, runs `.copr/Makefile` to make the source RPM (that step
has network, for the crates), then builds it without. CI's `rpm` job runs the
same Makefile.

To set it up once:

1. Press **Tag versions** first (above) if older versions have no tag yet.
   Tags on commits from before `.copr/Makefile` existed fail to build on Copr;
   that does no harm, but they needn't be sent there.
2. On Copr, make a **New Project** called `virt-oxide`. Tick the newest Fedora
   releases for `x86_64` (they need Rust 1.100, so Fedora 44 or later) and
   **Follow Fedora branching**, which adds new releases as they come out.
   Leave internet access during builds off.
3. In the project, **Packages > New package**, source type **SCM**:
   - Package name: `virt-oxide`
   - Clone URL: `https://github.com/JustAWhiteBloodCell/virt-oxide.git`, with
     those capitals: Copr compares it with what GitHub sends
   - Committish and subdirectory: empty
   - Spec file: `packaging/rpm/virt-oxide.spec`
   - Build SRPM with: **make srpm**
   - The auto-rebuild option: ticked
4. Press **Rebuild** on the package to build `main` now.
5. In the project's **Settings > Integrations**, copy the GitHub webhook URL
   and add `virt-oxide/` to its end. Our tags are `v7`, not `virt-oxide-7`, so
   Copr can't tell the package from the tag. The URL is a secret: anyone who
   has it can start builds.
6. On GitHub, **Settings > Webhooks > Add webhook**: paste the URL, content
   type `application/json`, **Let me select individual events**, and tick only
   **Branch or tag creation** (untick **Pushes**).

After that, **Tag versions** is all it takes: the package goes to Copr as soon
as the tag exists, before the GitHub release is published.
