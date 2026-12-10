# 19 Files: the shutdown button in front of each file with a session

## Goal
In the Files panel the ⏻ button that shuts down a file's Python session is in front of
the name, as in the list "Running outside this folder", for every file with a session.
Names stay aligned whether a file has a session or not.

## Findings
- `file_view.rs`: `file_row` draws the file's button and, for a file with a session,
  `shutdown_button` (a drawn power symbol, `UiAction::Shutdown`) right-aligned after the
  name. The rows of "Running outside this folder" have it before the name.
- Only files with a session (`Snapshot::sessions`) can be shut down; its hover shows
  the memory used.

## Decisions
(By convention.)
- The button comes first in every row with a session, in the tree, in Modules and in
  filtered lists; rows without a session keep an empty slot of the same width, so the
  names line up. Behaviour, hover and what it shuts down are unchanged (also the file
  shown, as now).

## Design
`file_view.rs`: `file_row` draws `shutdown_button` (or `ui.add_space` of its width)
before the selectable name; the right-to-left layout goes. The directory rows of the tree
get the same indent so files and folders line up.

## Tests
`egui_kittest`: the shutdown button of a file with a session is left of its name and
sends `Shutdown`; names of files with and without a session start at the same x.

## Docs
Spec, where the Files panel describes ending sessions.

## Done
As planned, with two details from the code: the empty slot is an allocated, invisible
button-sized space (`add_space` leaves out the item spacing that the button gets, so the
names did not line up). Folders are indented by the slot plus twice the button padding,
so that folder names start where file names do (the arrow sits to the right of the
power button's column). Test: `the_shutdown_button_is_in_front_of_the_name_and_names_line_up`.
