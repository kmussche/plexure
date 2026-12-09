# 18 Jobs and Database open in the bottom area

## Goal
Jobs, Statistics, Database and plugin panels (Pipelines) open at the bottom of the dock,
with Runs and Logging, instead of in the main area.

## Findings
- `Dock::add_panel` (`dock.rs`) already puts Runs, Statistics, Logging and plugin panels
  (`Tab::Panel`, so Pipelines) at the bottom (`Tab::is_bottom_panel`): beside another
  bottom panel if one is open, else a new area below the main one. Only **Jobs and
  Database** go to the main area (`add_to_main`).
- The spec ("Layout") says the Database panel is a tab of the main area.

## Decisions
(By convention.)
- Jobs and Database become bottom panels like the others; only where a panel opens
  changes. A saved layout, or a tab the user moved, stays where it is.
- No bottom area yet: made below the main area, as for the others today.

## Design
`dock.rs`: `is_bottom_panel` includes `Tab::Jobs` and `Tab::Database`; `add_panel` puts
them with the others. Other places open Jobs by `Request::new(Tab::Jobs, …)`
(`jobs_view.rs`, "Job…" in a node's menu; `export_dialog.rs`); check that
`handle_requests` opens panels through `add_panel` and only focuses one already open.

## Tests
`egui_kittest`: opening Jobs and Database from the View menu puts them in the bottom
area, beside Runs; with no bottom area one is made; a moved tab is opened where it is.

## Docs
Spec "Layout".
