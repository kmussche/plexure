# 0058 The documentation is one guide, with contents and a search of its own

- Status: accepted
- Date: 2026-12-16
- Commit: feat: the documentation has contents and a search, and goes from the idea to the advanced

## Context
The documentation tab was one long page, and Ctrl-F did not search it.

## Decision
`guide.md` stays the one source (wheel, `plexure docs`, the agent skill) and goes from the
idea to the advanced. The tab splits it at headings into a tree of contents which stays in
view, and searches with matches marked in the text (the `regex` feature of
`egui_commonmark`). Ctrl-F and Cmd-F focus the search while the tab is in front; Enter and
Shift-Enter step through the matches. On the web `index.html` keeps the browser's search
closed while the canvas says `data-takes-find`.

## Alternatives
- Several documents: each of the other readers of the guide would need them joined again.

## Consequences
Headings are part of the interface: they make the contents. Keeping the browser's search
closed was checked by hand only (Chromium).
