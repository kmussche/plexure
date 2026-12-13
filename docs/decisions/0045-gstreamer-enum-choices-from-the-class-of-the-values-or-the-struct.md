# 0045 Enumeration choices come from the class of the values, else the struct

- Status: accepted
- Date: 2026-12-13
- Commit: fix: enum properties of pipelines can be set with PyGObject 3.50 to 3.54
- Replaces: 0036

## Context
With PyGObject 3.50 up to 3.54 enumeration properties could still not be set:
`spec.enum_class` is the C struct `GObject.EnumClass`, whose `values` PyGObject gives as
its first entry only (`TypeError: 'EnumValue' object is not iterable`). The fake which
0036 tested with had a list there. The version which matters is PyGObject's, not
GStreamer's.

## Decision
- The choices are those of `spec.value_type.pytype`, the Python enum class, which every
  version has once it gave a value of the type (`_properties` reads before it describes).
- Before that, those of `spec.enum_class`. Of the struct, each number from `minimum` to
  `maximum` is asked for with `GObject.enum_get_value`; over 65536 numbers the property
  is entered as text.
- As in 0036: a property whose reading or description raises is read-only text with the
  error as its tooltip, the others still show; the outline shows a failed query with a
  warning sign and goes on asking.
- GStreamer in the flake stays the version of nixpkgs. The test takes the real struct
  from below the override of later PyGObject.

## Alternatives
- Reading the C array with `ctypes`: exact for any enumeration, but a wrong layout
  crashes the worker.
- `gi._gi.enum_add`, which later PyGObject uses itself: private, and not the same in all
  versions.
- An older nixpkgs or an overridden source in the flake to test against: the struct is
  there to be had without.

## Consequences
No check runs PyGObject 3.50; the fix was tried with 3.50.0 and 3.54.3 of older
revisions of nixpkgs. Those segfault reading a few properties (`cacatv` `dither`, one of
`webrtcbin`), which is left as it is.
