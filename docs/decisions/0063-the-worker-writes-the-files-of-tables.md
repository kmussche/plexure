# 0063 The worker writes the files of tables, asked like a picture

- Status: accepted
- Date: 2026-12-17
- Commit: feat: export tables as CSV, Parquet and other files

## Context
Exports (0024, 0025) wrote images and plots: the session fetches pixels with an
`ImageQuery` and encodes them in Rust. Tables were to be exported to CSV, Parquet and
other formats, with the same base directory, placeholders and protection against
overwriting. The data frame stays in the worker.

## Decision
- A table is a third thing an export can name. The format follows the extension.
- The worker writes the file, with Polars' own writers; Rust never sees rows. Arrays are
  written as CSV, TSV, JSON and NDJSON with the standard library, as Polars is optional
  and not imported for the script; their other formats need it to be imported already.
- The bytes are asked for with an `ImageQuery` with `file` set and answered as
  `ImageContent::File`, so that routing to named workers and everything after the bytes
  (held files, confirmation) is that of pictures.

## Alternatives
A request and event of its own: the same routing written twice. Writing the CSV in Rust
from pages of rows: the cells are text made for showing, and Parquet would need a Rust
writer.

## Consequences
`ImageQuery` is no longer only about images. The file passes through the pipe in base64
and is held in memory, which suits the small and medium tables this is for. Stored results
of `persist` nodes are not exported.
