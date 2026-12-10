# 20 Files: Modules sorted and grouped by directory

## Goal
In Modules mode the Files panel lists the files with nodes sorted and grouped under
their directory, so a long list can be read.

## Findings
- Modules mode (`FileBrowser::modules`, `file_view.rs::file_list` with `nodes_only`)
  lists the files of the search answer in the order they come, then files with a
  session that the search did not find; each row shows the name followed by its
  directory (`path_text`). With a filter the list is ranked (`fuzzy::rank`, at most
  `MAX_MATCHES`).
- The tree mode keeps which directories are open (`dirs_open`, saved).

## Decisions
(By convention.)
- **Without a filter**: grouped by directory, the directories sorted by path (the root's
  own files first), the files sorted by name in each; each directory is a collapsible
  heading with its path, open at first, its state kept like `dirs_open`. A row then
  shows only the file name.
- **With a filter**: the ranked flat list as now (ranking matters more than grouping).
- Files with a session that the search did not find go into their directory's group.

## Design
`file_view.rs::file_list`: when the filter is empty, group `matches` by
`Path::parent`, sort, and draw `CollapsingHeader`s (ids by directory) with `file_row`;
open state in `FileBrowser` next to `dirs_open` (`modules_open`), saved with it.

## Tests
`egui_kittest`: modules in two directories are listed under sorted headings, sorted
within; collapsing one hides its files and survives a restart; with a filter the list is
flat and ranked.

## Docs
Spec, where the Files panel describes Modules.

## Done
As planned. The open state is `modules_open` in `Root` (saved with `dirs`; `Root` is
`serde(default)`, so `SCHEMA_VERSION` is unchanged). The root's own files are under a
heading `./`. Headings are drawn after their rows in the `rows()` list used by the tests.
The test is `modules_are_grouped_by_directory_and_collapse_as_the_tree_does`.
