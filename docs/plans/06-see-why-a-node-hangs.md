# 06 Find and fix the hanging nodes

## Goal
Nodes no longer stay unfinished until a reload; and if something does hang, Plexure can
say where.

## Findings
Not reproduced. Several nodes take the same `pl.DataFrame`, no plots; the input is done,
some of the others stay running (spinner, listed in the Runs tab). The worker is asked
every few seconds which runs it has and a run it does not know is computed again, so it
most likely still counts them as its own: a thread of the worker which does not return.
Reading the queue and the worker showed no cause.

## Decisions
- It happens on a machine without network, root or other tools: what finds it has to be
  part of Plexure.
- `--max-runs 1` tells whether it takes two runs at once.

## Design
1. The worker registers `faulthandler` for `SIGUSR1`, so that `kill -USR1 PID` prints the
   stacks of its threads. Tried by hand: in a script, `faulthandler.register(
   signal.SIGUSR1, all_threads=True)` does this with 0.5.0 already.
2. A diagnostics report (`plexure diagnose` and a button): per node and context the
   engine's state, the queue and the runs underway with their worker, the last events and
   requests, and the stacks of each worker (`sys._current_frames`, answered by the thread
   which reads requests). A worker which does not answer is said to be so.
3. Try to reproduce: threads working on one `pl.DataFrame`, fan-out, caps; a stress
   example.
4. Fix what is found, with its test.

## Tests
As above; a CLI test of the report.

## Docs
Spec "Command line" and "Computation", guide.

## Done

- The reported hang is **not reproduced and not fixed**. Tried without a hang: threads
  on one polars 1.42.1 frame (2, 4 and 8, also with Python functions inside polars and
  polars inside those, on 4 cores); 150 rounds of changing a parameter in a headless
  session with fan-out, logging, printing, progress and `persist`, each with 2 and with 8
  runs at once. The diagnostics are what is to find it.
- Fixed one hang found by reading, with its test: a finalizer which logged while the
  worker wrote a line waited for the lock its own thread held, after which nothing of the
  worker ran or answered. It stops the whole worker and needs such a finalizer, so it is
  unlikely to be the one reported.
- A worker which does not answer is also sent `SIGUSR1` by the session, and its stacks
  are taken from its stderr into the report (on Linux, where `/proc` says that the signal
  is caught; else the report says how to send it).
- The button is in the Runs view and opens a window with the report, to copy.
- The stress example is `examples/fan_out.py`.
