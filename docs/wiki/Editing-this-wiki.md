# Editing this wiki

The pages here are copied from [`docs/wiki/`](https://github.com/justawhitebloodcell/virt-oxide/tree/main/docs/wiki) in
the repository every time it changes on `main`, by the
[wiki workflow](https://github.com/justawhitebloodcell/virt-oxide/blob/main/.github/workflows/wiki.yml). Edits made on
GitHub's wiki pages are overwritten at the next sync, so make them in the
repository instead. That way wiki changes are reviewed like code, and the
test suite checks them.

## Adding or changing a page

1. Edit or add a Markdown file in `docs/wiki/`. The file name is the page
   title with dashes for spaces: `GPU-passthrough-and-3D.md` shows as
   "GPU passthrough and 3D".
2. Link to other pages by file name without `.md`:
   `[Troubleshooting](Troubleshooting)`.
3. Link to files in the repository with full URLs on `main`, such as
   `https://github.com/justawhitebloodcell/virt-oxide/blob/main/docs/guide.md#the-console`, and to images with
   `https://raw.githubusercontent.com/justawhitebloodcell/virt-oxide/main/...`.
4. Add a new page to `_Sidebar.md` and to the table on `Home.md`.
5. Run `cargo test -p virt-oxide --test wiki`. It fails on a link to a page,
   file, image or guide section that doesn't exist, and on a page missing
   from the sidebar.

`_Sidebar.md` and `_Footer.md` are GitHub's special pages: they show beside
and below every page.

## What goes where

- **README**: what virt-oxide is, installing it, the first few minutes.
- **User guide** (`docs/guide.md`): every part of the app, kept in step
  with the code.
- **CONTRIBUTING.md**: building, testing and the layout of the code.
- **This wiki**: everything around the app: host setup, moving from other
  tools, hardware notes, troubleshooting and FAQs.

Don't copy text between them; link instead, so there's one place to fix.

## Style

Write for someone who knows VMware but not libvirt. Use plain sentences, name
buttons and menus the way the app shows them in **bold**, and put commands in
code blocks someone can paste.
