# 0064 Data frames of other libraries go through Narwhals, stored by their own

- Status: accepted
- Date: 2026-12-17
- Commit: feat: data frames of pandas and PyArrow

## Context
Only Polars data frames were tables. Scripts using pandas or PyArrow had to convert
them by hand, and mixing libraries in one graph needed nodes which only convert.

## Decision
- pandas, PyArrow, Modin and cuDF frames are looked at and converted with Narwhals, in the
  worker (`_frames.py`). Polars frames keep their own path, so that Polars needs
  nothing new.
- An input annotated with a data frame of another library than it is given is given it
  converted, just before the call, after `transform`. Without such an annotation it is
  given as it is.
- A pandas index which says something becomes columns when shown or converted.
- `persist` and export write with the library which made the frame. The return
  annotation says which library reads a stored file back. A library other than Polars is
  part of the persist fingerprint, so that changing it does not reuse old files.
- Tables of metadata with a shape, and browser nodes, stay Polars only. Lazy frames are
  not data frames.

## Alternatives
Storing everything as Polars: converting pandas loses a named index and makes nullable
integers floats, so a loaded result would differ from a computed one. Narwhals for
Polars too: one path, but a new dependency for every user of Polars. A column in the
database for the library: the annotation already says it.

## Consequences
pandas and PyArrow users need `narwhals` and, for dates, conversions and `persist`,
`pyarrow`. Modin and cuDF are not tested. Frames inside structured values are stored only
if they are of Polars.
