# 0057 A hang is found by a report Plexure makes itself

- Status: accepted
- Date: 2026-12-16
- Commit: feat: plexure diagnose and a Diagnose button say where a node hangs

## Context
Nodes were reported to stay running until a reload, on a machine without network, root or
other tools. It was not reproduced.

## Decision
`plexure diagnose` and a button in the Runs view report what the engine, the queue and the
driver hold, the last messages, and the stacks of each worker. A worker answers on the
thread which reads requests; one which does not is sent `SIGUSR1` to its `faulthandler`,
and its stacks are taken from its stderr (on Linux, where `/proc` says that the signal is
caught).

## Alternatives
- External tools such as `py-spy`: not there where it happens.
- A watchdog or timeout: ruled out already (0026).

## Consequences
The report must not wait for anything which may be what hangs. The reported hang is
neither explained nor fixed; a related one found by reading (a finalizer which logs while
the worker writes) is.
