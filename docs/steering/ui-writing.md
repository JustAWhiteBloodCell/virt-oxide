---
inclusion: fileMatch
fileMatchPattern: ["crates/vo-ui/**", "crates/vo-core/**", "docs/**"]
---

# UI text (U)

| ID | Rule | Check |
| --- | --- | --- |
| U1 | Never add text that points to where else a control lives, such as "Also in the Edit menu." Say what the control does, nothing more. | Test: UI strings containing "also in the", "also available", "can also be found", "also under the" |
| U2 | Plain words, no AI-sounding filler or sales pitch. | Test: UI strings containing "seamless", "robust", "leverage", "effortless", "powerful". Model for the rest |
| U3 | Text says only what is true right now. A hint names only what the VM really has (the "Ctrl+Alt to release input" hint on a tablet that held nothing). | Model |
| U4 | Long text is never cut off: errors open in full and can be copied; long names shorten with their state still visible. | Model |
| U5 | Don't explain what nobody asked about (the disk step's note on qcow2 snapshots). | Model |
