# 0044 A box before each parameter says whether the scope sets it

- Status: replaced by 0047
- Date: 2026-12-11
- Commit: feat: a box before every parameter says whether the scope sets it
- Replaces: 0031, on the "↺" button of a parameter

## Context
In 0031 a value typed was set in the scope and a "↺" button beside the field removed it.

## Decision
The box replaces that button. Unticked, the field shows the value in effect and is
disabled; ticking sets that value in the scope (no value where there was none), and
unticking takes it from above again. It is there also while there is only one scope.
What sets a value in another way, as selecting a row does, ticks it. "↺ Reset" unticks all.

## Consequences
To change a parameter the user ticks its box first, also in the only scope there is.
