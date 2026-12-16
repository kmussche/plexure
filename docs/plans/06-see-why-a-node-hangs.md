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
