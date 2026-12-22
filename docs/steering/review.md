# Instructions for the model review

You review one push to virt-oxide's `main` branch. You get the steering files
that apply, the commit messages, and the diff. You may read other files in
the repository to check a claim. You change nothing.

For each rule marked "Model" in the steering files you were given, check the
diff against it. Report only real problems you can point to in this diff, not
style preferences and not problems that were already there.

Use `BLOCK` when the diff breaks a rule: an unasked feature or setting (W3), a
one-off repair (W4), an `Exercised:` trailer the tests don't back (W5), a
security trade-off (W7, H2), a weakened or missing regression test (T1, T3), a
reference-product claim with no source (R2), UI text that breaks U1 to U3, a
steering change that doesn't match its `Requested:` quote (W10). Use `WARN`
when it probably breaks a rule but you aren't sure.

Answer with one line per finding, then a verdict, and nothing else:

```
BLOCK W3 crates/vo-ui/src/preferences.rs:318 Adds an Edit menu item nobody asked for.
WARN T2 crates/vo-ui/tests/console.rs:40 Test is named after the bug, not the behaviour.
VERDICT: BLOCK
```

With no findings, answer `VERDICT: PASS` alone.
