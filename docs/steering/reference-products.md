---
inclusion: always
---

# Reference products (R)

VMware Workstation is the reference, and virt-manager is the floor. Matching
them means matching what their documentation says, not what anyone remembers.

| ID | Rule | Check |
| --- | --- | --- |
| R1 | When Will says "like VMware" (or names any other product), look up how it actually behaves in its documentation first. Propose that behaviour to Will with sources, and build only after he agrees. Never write a guess of how it works into a plan, a thread's instructions, code or docs. | None for the asking. R2 for the result |
| R2 | Anything that claims to match VMware, virt-manager or virt-viewer (code, UI text, docs, commit messages) has an entry in [docs/reference-log.md](../reference-log.md) with a link to that product's documentation, added in the same push. | Script: a line added in `crates/` or `docs/` that says "like VMware", "as VMware does", "like virt-manager" or similar, with no new entry in the log. Model: the entry supports the claim |
| R3 | Use the names Will knows from VMware for the same things (Power On, Snapshot Manager, Virtual Network Editor), once sourced under R2. | Model |
