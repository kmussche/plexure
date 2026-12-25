# Plexure functional specification

## Introduction
Plexure allows you to structure Python code as a parameterized compute graph, run the
computations and visualize the results.

Plexure works on Python files: the graph is determined by importing them
(`plexure ui|web [FILE.py]`, or `plexure.show()` in the script itself, which does not work
from a REPL or notebook). There is no other graph input format.

This document says what Plexure does. Why it does it that way, where that was a choice,
is in the decision records of `docs/decisions/`.

## Choosing files
`plexure ui` and `plexure web` take an optional Python file and `--root DIRECTORY`
(default: the current directory). With a file, it is loaded. Without one, nothing is
loaded and the **file browser** is open.

The file browser is a panel with the tree of directories and Python files (`*.py`) below
the root, shown and hidden with "File browser" in the "View" menu. Hidden files and
directories, `__pycache__` and libraries of nodes (see "Libraries of nodes") are left out. Directories are listed when opened; "🔃 Refresh"
lists them anew. Clicking a file loads it; the browser stays. The toolbar names the chosen
file. Hovering a file, in the tree or a list, shows its module docstring if it has one (see
"Documentation").

"Files" and "Modules" at its top choose what it shows: the tree, or the **modules**, the
Python files below the root which define nodes, for projects where those are few among
many. Modules are grouped by directory: the root's own files first, then a heading per
directory, sorted by path, and the files below it sorted by name. The headings are a flat
list, not a tree. Clicking a heading closes its directory, and opens it again; all are
open at first, and which are closed is kept per root, apart from the directories of the
tree. Files are chosen, marked and shut down as in the tree; files with a session below
the root are listed even if they define no nodes.

- A file defines nodes if it imports `plexure` or `node` from it, under any name, and
  uses that as a decorator (`@plexure.node()`, `@px.node`, `@node()`). Files are read, not
  imported, and line by line: such a line in a docstring counts too, while nodes made
  otherwise (`wrap = plexure.node()`) or only imported from another file do not.
- Left out are hidden files and directories, `__pycache__`, `node_modules`,
  `site-packages`, virtual environments (directories with a `pyvenv.cfg`), links to
  directories and files over 1 MiB. `.gitignore` is not read.
- The search happens when switching to "Modules", showing the browser, changing the root
  and on "🔃 Refresh"; the files are not watched. After 50 000 files and directories it
  gives up, and the list says that it is incomplete.

The field "Filter by name" below filters both. While it has text, the browser shows a
flat list of the files whose path below the root matches, the best first, with what
matched marked: of all Python files under "Files" (also in directories not opened), of the
modules under "Modules", as a flat list without the groups by directory. Matching is fuzzy, as in fzf: each word separated by spaces has
to match as a subsequence; `'word` as written, `^word` at the start, `word$` at the end
and `!word` not at all. Case matters only for words with capitals.

- Enter opens the best match; "✖" or Escape clear the filter.
- At most 200 matches are listed, followed by how many more there are.
- Under "Files" the same is searched and left out as for modules (but files of any size),
  anew when starting to type.
- The filter is kept while switching modes, but not across restarts or roots.

- Reloading and watching apply to the chosen file.
- If it cannot be imported, the error is shown and the previous graph keeps working.
- Choosing another file keeps the **Python session** of the one shown (see below).
- Each file has its own values, node positions, open tabs and layout (see "Keeping
  state").
- Only files below the root can be chosen. A file given on the command line may be
  elsewhere. `--root` does not change how that argument or the working directory of the
  worker are interpreted.

### Sessions of other files
Showing another file does not end the Python session of the one before: its worker
process stays, with the imported modules, the parameter values and the results, and what
is running carries on. Choosing it again shows it as it was left, at once, without
importing or computing anything (but for figures, if the theme changed meanwhile, and
browser nodes, if their setting did). If it changed on disk meanwhile, it is only loaded
again by "⟳ Reload" or watching (or the button is
highlighted, if chosen). Choosing the file already shown does nothing, unless
loading it failed or its worker exited, which it then tries again.

A file which imports without defining any node gets no session: it is shown, with an
empty graph, but its worker ends right away, also when a reload leaves no nodes.
Choosing it again or reloading imports it anew.

A file with a session has a power button in front of its name in the file browser (files
without one keep an empty place of its width, so that the names line up, and folders are
indented to match);
hovering over it shows the RAM the session uses (and in the web UI that of this tab's
Pyodide worker for it). It **shuts down** the session: the processes and results are
gone, the values are kept (see "Keeping state"). Shutting down the file shown leaves no
file chosen. Files with a session which are outside the root (after changing it) are
listed below the tree, to be shut down there. Sessions also end when Plexure does, or
when their worker exits by itself. There is no limit to their number.

In the web UI the sessions are the server's, shared by all browser tabs. Each tab keeps
its Pyodide worker of every such file too (once it has imported the file), so that
switching back does not start Python anew. Browser nodes of a file which is not shown
only finish what they were computing, and carry on once it is shown again. However many
files there are, a tab keeps at most one spare worker.

### Changing the root
The file browser's "📂" button ("Change root folder") opens the picker of folders (see
"The file and folder picker") to choose another root. It starts in the current root; the
roots there were before (the latest first, at most 10, without the current one) are its
"Recent" places, each removed from the history with its "✖". "Pick folder" makes the folder
listed, or the one selected in it, the root.

The file shown stays, with its values and results, even if it is outside the new root.
The root is not kept across restarts: `--root` (or the current directory) decides where
Plexure starts; the history is kept (see "Keeping state").

Since only files below the root can be run, being able to change it means being able to
run any Python file of the machine. The native UI always can. The web server allows it:
- when listening on a loopback address (the default), and only for requests whose
  `Host` is `localhost` or a loopback address, so that neither a web page nor a proxy
  makes it reachable from elsewhere;
- else, or for other hosts, only with `--allow-root-change`.

Otherwise the web UI has no button. All browser tabs share the root.

## Skills for AI agents
`plexure agent setup claude|pi` installs the user documentation (see "Help,
documentation and licenses") as a skill of a project, so that an AI coding agent working
there knows how to write Plexure files. It writes a `SKILL.md` in the Agent Skills format
(a `name`, a `description` of when to use it, then the documentation) where the agent
looks for the skills of a project:

| Agent | File |
|---|---|
| `claude` (Claude Code) | `.claude/skills/plexure/SKILL.md` |
| `pi` | `.pi/skills/plexure/SKILL.md` |

`--dir DIRECTORY` is the project directory (default: the current one); it must exist.
Running it again updates the file after an upgrade of Plexure, and says whether anything
changed. A file there that Plexure did not write is left alone, with an error, unless
`--force` is given.

`plexure agent update` writes the skills of a project again, those of every agent which
has one there, and adds none. It takes `--dir` and `--force` as `setup` does and says for
each skill what changed; one which cannot be written does not keep the others from being
updated, and makes the command fail. Without any skill it says so.

## Command line
Graphs can be computed with from the command line, mainly for AI agents. The commands
talk to a process which holds a session: the native UI, the web server, or a headless
one. `plexure start
FILE` makes a **headless session** in a background process, which keeps its Python
worker, parameter values and results between commands. It computes `browser` nodes
itself, like the native UI. It restores nothing of what a UI keeps, but the values of its
scopes are kept with the file, in the database of results (see "Scopes of the session"),
so that a session started again has them.

| Command | Does |
| --- | --- |
| `start FILE` | Starts a session, unless there is one of the file, and prints its status once the nodes settled. `--database`, `--data-storage`, `--max-runs N` (how many nodes are computed at once, see "Computation"), `--idle-timeout MINUTES` (default 240, 0 never). |
| `set NAME=VALUE... [--scope PATH]` | Gives parameters values at once, so that dependents are computed once, then waits and prints the status. The values go into the scope `PATH` (made if it is missing, see "Scopes of the session"), else into the main scope, `Default`. For a scope other than the main one nothing is waited for, as nothing is computed there unless something has it in view: the status is that of the scope. |
| `show NODE [--full]` | Waits for the node and what is upstream of it and prints its result. Counts as showing it, so a lazy node is computed, and stays wanted. |
| `show NODE --with NAME=VALUE...` | The same for other values: computes the node in a context of its own below the main scope (see "Contexts"), with the values given (checked as `set` checks them; nothing is computed if one is wrong), prints what `show` prints, and drops the context. The session's values do not change, and what does not depend on the values given is not computed again. |
| `show NODE --scope PATH [--with ...]` | The same with the values of the scope `PATH` (which has to be there; `show` makes none): in a context below it, which goes once the node is shown. |
| `scope [create PATH \| rename PATH NAME \| move PATH TO \| delete PATH]` | Lists the scopes of the file as a tree, with the values each sets itself (the main one marked), or makes one (with those above it which are missing; refused if it is there), gives one another name, moves one below another (`/` is the top) or deletes one. The rules are those of "Scopes of the session". Prints the scopes. |
| `wait [NODE]` | Waits and prints the status. |
| `logs [--node] [--level] [--tail N]` | Prints the latest log records of the file. |
| `runs [--tail N]` | Prints the latest runs which ended and those underway, and how many wait for a place (see "Computation"). |
| `diagnose` | Prints a report of what the session and its Python workers are doing, for when a node does not finish (see "When something does not finish"). Does not load a changed file first. |
| `confirm NODE` | Confirms the call the node waits for, its own or upstream. The user should decide this, also when an agent types it. |
| `cancel NODE` | Asks its run to stop; only of cancellable nodes. Does not load a changed file first. |
| `resume NODE` | Runs a cancelled node after all. |
| `disable NODE`, `enable NODE` | Disables a node, or enables it again (see "Disabled nodes"). One disabled in the code cannot be enabled. |
| `recompute NODE` | As in the UI. |
| `clear NODE` | As 🗑 in the UI: removes the stored results of the node and of what depends on it, in the database (files included) and in memory. What is shown stays. A table which no longer fits is made again (see "Origin, recomputing and clearing"). |
| `history NODE` | Prints rows of the stored results of a `persist` node, like those of a data frame. |
| `annotations NODE` | Prints the records of the tables of metadata its images have, for the current parameter values, with what is not saved. Read only. |
| `database [drop TABLE]` | Lists the tables of the database of results of the file, as the Database panel does (see "Database explorer"); `drop` deletes one, where the panel may. |
| `job [NODE[,NODE] NAME=VALUES...] [--confirm NODE] [--parallel N] [--yes] [--save] [--cancel ID]` | Runs a job once (see "Jobs"): values separated by commas, `START:STOP:STEP`, or `*` for every choice; each `confirm` node it would run has to be given with `--confirm`. Without nodes, lists the jobs of the file; `--cancel` ends one (a job of the code only stops). Prints the jobs. `--save` keeps the job with the file as an automatic one instead of running it once. `sweep` is an alias of `job` (the old name). |
| `job run ID`, `job pause ID`, `job resume ID` | Runs the listed job `ID` again from its first combination (this is how a job the file declares is started, see "Jobs in the code"), has it start no more combinations, or lets it go on. Prints the jobs. |
| `metadata [migrate NAME \| archive NAME]` | Lists the tables of metadata of the file (see "Metadata"): what they are kept by, how many records are saved, how many changes are not, which nodes edit them and why one cannot be used; and the tables the database has records for which the file has no use for. `migrate` and `archive` deal with one whose model changed. |
| `status` | Prints the parameters (value, default, invalid, choices) and every node: its inputs and bindings (of a conditional one the branch in use), return type and state, with the parameters a waiting one misses. A done node says if its result came from memory or the database, and a `persist` node why it keeps nothing, if so, and whether clearing would start a new table. |
| `reload` | Imports the file again. |
| `sessions` | Lists the sessions: id, kind and file. |
| `stop [--all]` | Ends a session, giving cancellable runs the time to stop. |

- A parameter is named by its label (the name of an explicit one, `node.input` for an
  implicit one) or as `node.input` for any input it feeds. If a name or value is wrong,
  nothing is set.
- All but `start` and `sessions` are for the session of `--session ID` or `--script
  FILE`, else for the only one whose file is below the current directory.
- Before anything else, a changed file is loaded again (not for changed modules it
  imports). If loading fails, the commands print the Python error and do nothing; the
  session stays.
- Waiting is limited by `--timeout SECONDS` (default 60). Computing goes on.
- Results are printed as text, shortened to 4000 characters without `--full`.
- Of a data frame, `show` prints a range of rows (`--rows`, default 20, at most 1000,
  from `--offset`), sorted by `--sort COLUMN` (`--desc`).
- An image or plot is written as a PNG file (`--png FILE`, else next to the session's
  socket, removed by `stop`) as it is shown at first: with `vmin`/`vmax`, without
  overlays, which are counted. `--index` chooses one of a batch.
- `--tree` lists the parts of a structured value, numbered from 0 (100 at a time, from
  `--offset`), and `--at 1.0` goes to one by those numbers; a data frame or image there
  is shown as a result is.
- `--json` prints reports as JSON (every command but `stop`).
- Exit codes: 0 success; 1 error; 2 usage; 3 a node considered failed, was cancelled or
  has a failed one upstream; 4 `show` found no result; 5 still underway. `status` is 0
  unless loading failed.
- A session is of the interpreter (`$PLEXURE_PYTHON`) and `$VIRTUAL_ENV` it was started
  with, and of one build of Plexure; commands from others are refused, but for `stop`.
  What it and its workers print goes to a log file which `start` names.
- A session is reached through a Unix socket named by its process id, in
  `$PLEXURE_RUNTIME_DIR`, else `$XDG_RUNTIME_DIR/plexure`, else
  `$XDG_STATE_HOME/plexure/run`. Only the user can enter the directory: whoever can
  connect can run code.

### Sessions of a UI
`plexure ui` and `plexure web` (also from `plexure.show()`) take commands about the file
they show, so that a user can open it and an agent join in. For such a file the commands
go to the UI rather than to a headless session, and `start` starts nothing.

- What a command does shows up in the UI like what another browser tab does. Parameters
  set by both are as set last.
- A command is only for the file shown. It never changes which one that is, and fails if
  it was changed meanwhile.
- A changed file is loaded by the next command, whatever "When the file changes" says.
- `stop` never closes a UI, and a UI does not end for being idle.
- While a UI has yet to restore its state (a web server no browser has opened), nodes
  with parameters wait for it, and the commands say so. `set` ends that wait.
- `browser` nodes of a web server are computed in browsers, so commands have no result of
  them; the native UI computes them itself.
- Whoever can use the socket (the user's own processes) can run nodes of a UI. If the
  socket cannot be made, the UI warns and works without.

### Serving the web UI of a session
`plexure web --attach [FILE]` has the process holding a session (headless or native UI)
serve the web UI too and prints its address; of a web server, or when it already does,
that one. The session is the one of `FILE`, `--session ID`, or chosen as for the other
commands. `--host` (default 127.0.0.1) and `--port` (default 8080) are as for `web`.

- All UIs of the session share the worker, parameter values, results and the file shown.
- The session computes `browser` nodes itself, also for browser tabs, which offer no
  choice about it.
- The root can be changed through this server only from this machine and when listening
  there.
- It serves until the process ends. A headless session a browser is connected to does not
  end for being idle.
- What a web UI keeps (see "Keeping state") is not restored into a headless session.

Not possible from the command line: clearing stored results, changing, saving or reverting
metadata, selecting rows and plot events.

## Creating the compute graph
The compute graph is a directed graph where nodes represent operations and edges
represent data dependencies. An initial compute graph can be created as follows:
```python
from plexure import node, bind, Parameter

@node()
def compute() -> int:
    "Some very complex computation"
    return 42

@node()
@bind(value=compute)
def answer(value: int) -> str:
    "Formulate the answer to the ultimate question"
    return f"The answer is {value}"
```
In this graph there are two nodes (created using the `node` decorator) and one edge
(created with the `bind` decorator). The following conditions must hold when creating
compute graphs:
1. A `bind` decoration is only allowed after a `node` decoration (written below it)
2. Each `bind` decoration connects one or more input values, multiple `bind`
   decorations can be combined
3. Parameter and return type annotations are required
4. The resulting graph must be acyclic
5. Names of nodes are unique: the command line, stored results and saved places find nodes by
   them. A second node of a name is refused (see "Libraries of nodes")

In the above example the nodes are inserted into the *global* compute graph. Initially
this is the only supported way.

A parameterized compute graph allows node inputs from user-specified parameters. There
are several ways for using parameters:

```python
@node()
def foo(x: float) -> float:
    "Non-bound inputs result in implicit parameter definitions"
    return 2*x

param = Parameter[float]()

@node()
@bind(x=param)
def bar(x: float) -> float:
    "Binding inputs to a Parameter results in explicit parameter definition"
    return 2*x

@node()
@bind(y=param, z=bar)
def baz(y: float, z: float) -> float:
    "The same explicit parameter can be bound in multiple nodes"
    return 3*y + z
```
An explicit parameter that is shared between multiple nodes can only have a single value
per execution. In the example above `bar` uses `param` as its input `x`, and `baz` uses
it as `y` while also depending on `bar`. So `z = 2*param` and `baz` returns
`3*param + 2*param`.

A parameter is made with its type in brackets, as in `Parameter[float]()`; this is the only
way, and `Parameter(float)` raises an error saying so.

An explicit parameter can be given a name: `Parameter[float]("scale")`. Unnamed ones
are shown as `parameter N`, implicit ones as `node.input`. An explicit parameter is part of
the graph once an input is bound to it, or selecting sets it (see "Selecting from
results").

### Limits, choices and defaults
`Parameter[T]()` takes keyword arguments which say more about its values than the type. Only
explicit parameters have them.

| Argument | Types | Meaning |
|---|---|---|
| `min`, `max` | `float`, `int` | the least and most a value may be, inclusive; either or both |
| `step` | `float`, `int` | what the arrows add and subtract; positive |
| `min_length`, `max_length` | `str` | the number of characters (Unicode code points); either or both |
| `choices` | `float`, `int`, `bool`, `str`, `pathlib.Path` | what can be chosen: a list of values, or a dict from labels (`str`) to values; with a dict, `default` may be a label or a value (a label wins if it is both). Not with any of the above |
| `extensions` | `pathlib.Path` | what the files may end in: a `str` or a list, with or without the dot. Not with `choices` (see "Paths") |
| `path_type` | `pathlib.Path` | `"file"`, `"directory"` or `"both"`. Not with `choices` (see "Paths") |
| `keep_recent` | `str`, `pathlib.Path` | `True` (20) or how many values used are kept to be picked again. Not with `choices` (see "Recent values") |
| `enable_search` | shown as strings | the choices or recent values can be searched (see "Searching") |
| `default` | all that can be entered | the value until one is entered |
| `description` | all | what it is for, in Markdown (see "Documentation") |

Values are of the parameter's type (an `int` is fine for a `float`; also what numpy's
numbers convert to). These raise: an argument for a type it is not for, a value of another
type, NaN, `min` above `max`, `min_length` above `max_length`, equal values in a list of
choices, and a `default` which the limits or choices do not allow.

- A value outside the limits, or not one of the choices, is **invalid**: the text stays,
  marked, and counts as no value. It is valid again when the limits allow it. Nothing is
  clamped.
- A value which was fine and which the limits or choices **no longer allow**, after a
  reload or new ones from a defining node, gives way to the default, if there is one.
  Without one it stays, marked invalid (a choice which is gone is dropped).
- `step` does not limit what can be typed: it need not be a multiple of anything. With it,
  the field has up and down arrows, as buttons and as the arrow keys while it has focus.
  They add or subtract the step from the value there (without snapping to a grid) and stop
  at the limits. Without a value they start at `min` (up) or `max` (down), else at 0.
- With choices, and for a `bool`, the value is chosen from a dropdown, by label, which begins
  below a parent scope with "Use parent" (see "Scopes"). In a
  list the label of a `str` is the string itself and of other values their `repr` (if that
  makes two look the same, all are `repr`s). The function gets the value. Results are kept
  by the value (see "Caching and persistence"), while what is restored after a reload or
  restart is the label.
- `default` takes precedence over the Python defaults of the inputs bound to the parameter.
  A Python default which the limits or choices do not allow does not prefill.

### Paths
Inputs annotated `pathlib.Path` are parameters too, implicit and explicit ones (only the
class itself, not other classes of that name). The function gets a `Path` of the text
entered, as it is: relative paths are relative to the working directory of Plexure, which is
that of the functions, and `~` is not expanded. The empty text is unset. Python defaults
(`Path` or `str`), `default` and choices prefill as for other types. Whether a path exists is
not checked, as it may be a file still to be written.

Nodes can return a `Path` too, which is shown as its text. As an output it is like `str`:
wherever this specification says `float`, `int`, `bool` and `str` of results (the database,
`persist`, history, stored results), `pathlib.Path` is one of them, kept as text and given back
as a `Path`. A result which is not a `Path` (such as a `str`) gets the type warning and is
not stored. Fields of models of metadata cannot be paths.

- `path_type` says what can be picked; the default is `"file"` with `extensions`, else
  `"both"`. `extensions` with `"directory"` raises.
- `extensions` match the end of the name, whatever the case, so `".tar.gz"` works. With
  `"file"` a typed path ending otherwise is invalid; with `"both"` it is not, as it may be a
  directory. They limit what files the picker lists.
- Beside the field, "📂" opens the picker (see "The file and folder picker"). It starts in
  the folder of the current value (the working directory if that cannot be listed) and
  shows folders and the files which fit the extensions. It picks a file, a folder or
  either, as `path_type` says. A name which does not exist yet is typed into the
  parameter's field. At most 2000 entries of a folder are listed.
- A picked path is relative if it is below the working directory, else absolute.
- The files are those of the machine the functions run on, also in the web UI. There, who
  may not change the root (see "Changing the root") can only browse below the root.
- A selected row or stored result sets a path from a text column, and `setter` takes a
  `str` or a `pathlib.PurePath`. Databases and history data frames have paths as text.
- Browser nodes get a `Path` too, of the browser's own file system, which does not have the
  server's files.

### The file and folder picker
One window, the same in the native and the web UI, picks every path: the value of a
`pathlib.Path` parameter, the root, the base directory of a job's or an export's files,
and (in save mode) the folder and name of a file to write. Paths are those of the machine
of the session, so the window lists them through the session, not through the browser.
It works as file dialogs usually do:
- a breadcrumb of the folder, each part a button, and "⬆" for the parent folder;
- a path field. Typing a folder lists it, Tab completes the name as far as the entries
  agree (and goes into a folder which is the only match), Enter opens a name which is
  listed (a folder is entered, a file picked or, when saving, taken as the name) and
  else lists what is typed. It may start with `~`, or be relative to the working directory;
- the listing, folders first and then files, by name, "Hidden" (names starting with a dot)
  and a filter by name, fuzzy, where Enter takes the best match;
- a click selects, a double-click (or Enter on the selection, with the arrow keys moving
  it) enters a folder or picks a file, and Escape closes the window. The button, "Pick
  file", "Pick folder", "Pick" or in save mode "Save", picks the selection, or in folder
  modes the folder listed; it says "Replace" for a name which is there;
- save mode has a field for the name of the file and lists only the files with one of the
  extensions asked for, adding the first to a name which has none;
- "Places": "Home" (not for those who may not change the root), "Root folder" and
  "Recent", the folders picked from before for this kind of pick (the root, a path, the
  base directory of exports), the latest first and at most 10, each removed with its "✖".
  They are kept for Plexure as a whole (see "Keeping state").
Those who may not change the root (see "Changing the root") only see what is below it:
the breadcrumb starts at the root, there is no parent above it, and the session refuses
any listing outside.

### Recent values
With `keep_recent`, every usable value a parameter is given (typed, picked, selected or set
by a plot) is kept, the latest first, without duplicates; the oldest make room. Not kept
are defaults never entered, values restored after a restart, invalid values and the empty
string. "🕘" beside the field lists them: clicking one enters it, "✖" forgets
it.

They are kept in the database of results of the script (see "Database"), by the script and
the label and type of the parameter, so they survive restarts and are shared by every UI,
and between clones of a repository. The database is only made once there is a value to
keep. Where it cannot be used, they last as long as the session.

### Searching
`enable_search` needs `keep_recent` or choices which are shown as strings: choices of a
`str` or `pathlib.Path`, choices given as a dict (the keys are shown), enums, flags, and
`Literal`s of strings and enum members only. The list of recent values, or the dropdown,
then has a search field at the top, focused when it opens. It matches like the file
browser's filter (fuzzy, best first, matches marked), and Enter takes the best match (for
flags, ticks or unticks it).

### Documentation
Users can document nodes (their docstring), explicit parameters (`description`, also of a
returned `Parameter`) and files (the module docstring). All of it is Markdown, shown without
images, and is not part of fingerprints or cache keys. The indentation of the code is
removed as by Python's `inspect.cleandoc`; a blank one counts as none.

- Input and output tables: hovering the name of a parameter or node shows it in a tooltip,
  for parameters below the type and limits. The description of a parameter defined by a
  node is there once the node has run, and is kept like its limits. Implicit parameters
  have none.
- File browser: hovering a file shows its module docstring, in the tree and in lists. The
  file is read, not imported, anew each time the pointer comes to it: the first statement
  has to be a string literal (not an f-string or bytes). Files over 1 MiB have none.
- A text of more than 18 lines or 1200 characters is shortened in the tooltip to at most 12
  lines and 800 characters, ending between paragraphs where it can, with a "Read more…"
  button. That opens a window like "About Plexure" with all of it, titled with the name,
  closed by "Close", Escape or a click outside.
- The graph view shows the first line of a node's docstring, without the Markdown marks of headings, code and strong
  emphasis.
- The header of a node box in the graph view has small marks, at its left after the Pyodide mark of
  browser nodes, for what is declared on it: ⚡ `cache=True`, 🗄 `persist=True`, ✔ `confirm=True`.
  They are those of the rows of the outputs (none for ⚡ and 🗄 while debug display is on; 🗄 crossed
  out where persistence is off, with the reason on hover). Hovering a mark says what it means. The
  values are those Nodes shows: those of the scope shown in Control. A node with a
  result for them (state done, whatever its origin) has an eye 👁 at the left of its
  header (see "Previews of results in the graph" below); ⚡ is drawn in the accent colour when that result came from the cache and 🗄 when it came
  from the database, otherwise weak. A node nothing shows (lazy, idle) whose result for the values
  is in the memory cache also has the strong ⚡: showing it would cost nothing (`Snapshot::cached`,
  `ContextSnapshot::cached`; the database is not looked up for idle nodes).

#### Previews of results in the graph
Clicking the eye of a node (hover: "Click to show a preview of the result") opens a small preview
next to the node box: to its right, level with the header, or if a box or another preview is there
the nearest place where none is. Nothing else moves. It is dragged on its own, by any part of it
which is not a button, and its place is not kept: closed and opened again (or after a restart) it
is next to its node again. Clicking the eye again, or the ✖ of the preview, closes it. Not a click on the box: that selects the node. Several can be open; they are
drawn in the scene over the graph, so they move and zoom with it. They are of the session of the UI
(by node name, not saved) and close when their node is gone after a reload. What they show is of
the result Nodes shows (that of the scope shown in Control):
- an image: a thumbnail, at most 200 points on its longest side (the whole image, index 0, asked
  with an `ImageQuery` and shrunk in the UI);
- a plot: its picture, asked for with a fixed small `PlotRender` (Agg, 320 × 240 pixels at the
  figure's own dpi) and drawn at most 200 points wide, so that the worker does not draw a full-size
  picture;
- a data frame or array: its shape, `1 204 rows × 7 columns` (no query);
- anything else: its text as in Nodes, cut to a few lines.
While the node is computed again, the previous preview stays under a spinner; without a result the
preview says what the state is ("waiting for input", the failure). Nothing is asked of a run which
is gone.

### Parameters defined by nodes
A node can return a `Parameter`, so that what it is like depends on data:

```python
@node()
@bind(frame=load)
def threshold(frame: pl.DataFrame) -> Parameter[float]:
    return Parameter[float](min=frame["x"].min(), max=frame["x"].max())

@node()
@bind(t=threshold)
def select(t: float) -> int: ...   # receives the value entered
```
- The return annotation must be `Parameter[T]`, `T` being `float`, `int`, `bool`, `str`,
  `pathlib.Path`,
  an enum, a flag or a `Literal`. The function must return a `Parameter` of that type,
  without a name; anything else fails the node. It takes all the arguments above.
- The parameter has the name of the node. Inputs bound to the node are bound to the
  parameter: they get the value entered, not the `Parameter`. A parameter returned this
  way is not added to the graph; there is one per node.
- Such a node cannot have `persist`, `browser=True`, `image` or `plot`. It can have `cache`, be
  bound to anything (other parameters, also defined ones) and be bound to by browser nodes.
- While the node has no current result (waiting, running or failed), the input field is
  disabled and the nodes bound to the parameter wait (or show which node failed). Results
  they already have stay while the value stays the same, and a stored result (`cache`,
  `persist`) for the entered value is used right away, without checking it against limits
  which are not known yet. Choices are taken to be as they were last.
- When the node returns, the value is checked against the new limits. Nodes bound to the
  parameter are only computed again if what they get changed: another value (such as the
  same label of choices now standing for another one), or one no longer allowed.
- A top-level scope copies `default` when the node first says it there, and keeps that
  value when the node returns another one (see "Scopes of the session").
- It is **no data dependency**: for caching and persistence only the value counts, and
  neither the node nor what is upstream of it is upstream of the nodes bound to the
  parameter. So 🔄 and 🗑 do not pass this way, and highlighting only when asked to (see
  "User interface").
- The output of the node is the `Parameter` as text.
- **Optional.** Annotated `Parameter[T] | None` (or `Optional[Parameter[T]]`), the node may
  return `None`: with the current settings the parameter is **not used**
  (`graph::Parameter::optional`; the worker answers without `Output::parameter`). An input
  bound to it is then treated exactly as one whose conditional binding chose nothing (see
  "Conditional bindings"): it gets `None`, or its Python default (`Arg::Absent`), its edge
  from the parameter is a `Branch` edge, so the parameter is in no parameter set and not
  part of any key (its column is empty in stored rows, see "Persistence"), and changing it
  computes nothing. The engine notes it (`Param::unused`, `graph::Parameter::unused`, in
  the graph of the snapshot) until the node returns a `Parameter` again; while the node
  runs again, the nodes bound to it wait as for any defined parameter, and keep what they
  have. A change between used and not used computes the nodes bound to it again (or finds
  what is kept for them).
  - Inputs bound to such a node (also as a branch of a `conditional`) must take `None`: an
    annotation which allows it, or a default; else binding fails. It cannot be the
    condition of a `conditional`.
  - The parameter stays in Parameters, grayed out as parameters not in use are, its
    field disabled, with "Not used with the current settings: `node` returned None" as
    tooltip; the graph view grays its box. The value entered is kept (`plexure set` is
    accepted and stored) and used again when the node returns a `Parameter`; `plexure
    show` adds "not used: `node` returned None" to its line.

### Conditional bindings
`@bind(x=conditional(...))` feeds an input from one of several **branches**, chosen by the
value of a parameter. Only the branch in use is computed and given, so the parameters only
the others have do not make the node compute again.

```python
@bind(estimate=conditional({"quick": quick, "exact": exact}, method),
      factor=conditional(correction, corrected))      # None where corrected is false
@bind(estimate=conditional([quick, exact, 3.0]))      # the user chooses
```
- The **condition** is a `Parameter`, a node returning one, or a node returning a plain
  `bool`, `int`, `str`, enum (not flags) or `Literal`, the second argument or
  `condition=` (both is an error). The engine evaluates a parameter from its value; for a node
  it has the **worker** say which branch the result chooses (`Output::decision`, see below),
  and the bound node waits until it has run.
- **Forms.** One source (a node or a `Parameter`) with a `Parameter[bool]`: one branch, `true`.
  A mapping with a condition of type `str`, `int`, `bool`, enum or `Literal` (flags
  cannot): the keys are labelled as the values of the condition are (`true`/`false`, the text
  of a number or string, the names of enum members or the text of `Literal` values), a
  key which is not a value, or has the wrong type, is an error. A list or tuple of options, or a mapping without a condition (its keys, as text if they are
  not, are the labels, two the same are an error), takes
  no condition: the input has an implicit parameter of its own (`node.input`, the
  first option at first) whose choices are the **labels**: the names of nodes, the names of
  `Parameter`s (which need one), `str` of a string and `repr` of any other constant; two the
  same are an error. A branch is a node, a `Parameter` (or a node returning one: the value
  entered), or in mappings and lists a **constant**, which Python keeps and the function
  gets as it is.
- **No branch.** Where the value of the condition has no branch, the input gets nothing: `None`,
  or its default if it has one, which `optional` in `graph::Conditional` says (the
  annotation allows `None`, or there is a default). Else the node fails with
  "`node.input` has no source when `condition` is `value`". Where the values are known
  (a `bool`, enum or `Literal` condition, one source) and some choose nothing, `optional` is
  required when decorating. Where the condition has no value (as long as it is unset), the node
  waits, like for any parameter.
- **Decided by a result.** A node which decides a conditional binding (`node_decisions()`
  tells the worker: its type and, for an enum or `Literal`, the labels with their values)
  has `Output::decision`: the label of the branch its result chooses (`true`/`false`, the
  text of an `int` or `str`, an enum member's name, the text of a `Literal`), none if it chooses
  none (no key, or not of the type). `Conditional::by_node` is that node, and the edge from it
  `EdgeKind::Decision`: like a data edge, the bound node waits for it and it is upstream (so
  recomputing and clearing it passes on, and its parameters and version count), but nothing is
  given to the function. The engine finds the branch in use (`Engine::use_branches`)
  from the result of the node once it is done: until then none is, so that only the
  parameters of the deciding node count, and the bound node waits (`Engine::branch`). A
  result no branch is for is the same as a value of a parameter no branch is for. It
  is no parameter, so that nothing is shown to enter; the label of the result is part of no
  key (the parameters the node depends on say it, as for all results). The input does not
  have to be `optional` for what the node returns, as the values are not known.
- **In the graph.** `Binding::Conditional` has the condition, the branches (each a label
  and a `BranchSource`: node, parameter or constant) and `chosen`, the branch in use, which
  the engine finds from the values of the parameters before it schedules (`Engine::
  use_branches`, `Graph::choose`, which makes the graph again with the edges of the new
  choice). So the graph the engine and snapshots have is that of what is chosen. Edges: the
  condition is an `EdgeKind::Condition` (it counts as a parameter of the node), the branch in
  use is a `Data` edge (or `Argument` for a parameter), the others are `EdgeKind::Branch`:
  they order and lay out the graph, nothing waits for them or gets from them and they pass
  no parameters. Hence the parameters which affect a node, cache keys, 🔄 and 🗑 follow
  the branch in use, and the same result is found again when the choice is back. The
  condition is always among them: results for other choices are told apart even if
  the branches have nothing of their own.
- **On demand.** A node only taken by branches, or by nodes which only are, is computed like
  a lazy node (see "Lazy nodes"), not by itself: when a branch in use of a node to be computed
  takes it, when it is in view, or after "▶". `Graph::on_demand`. What was computed stays
  while the branch is not in use, until the inputs change.
- **Unused.** A node whose every consumer is a branch not in use, or itself such a node, is
  *inactive* (`Graph::inactive`), and a parameter which only inactive nodes use is not *in
  use* (`Graph::parameter_in_use`). The graph view and the list of parameters show both
  grayed (40%, and "Not used with the choices made" for a parameter); they can still be
  given values. Branch edges are dashed and faint.
- **Persistence.** A `persist` node may have conditional inputs, or depend on nodes which have.
  Its table is made of what *every* choice can make a result of, so that it does not change
  with the choice (see "Caching and persistence"): a column for each parameter of each
  branch, empty (NULL) in a row where the branch the result was computed with does not have
  it. The condition always has a value. So `quick_n` is empty in the row of a result computed
  with `method = "exact"`, and both are found again when the choice is back, also after a
  restart.
- **Restrictions.** A server node cannot take a browser node as a branch, like for any binding.
  Types of branches are not compared with the input, as anywhere else.

Connected items are not type checked: Python gets the value and succeeds or fails.

### Transforms
`@bind(count=transform(table, lambda df: df.height))` gives the input what a small
function makes of what its binding gives, so that no node is needed just to take a
property.
- **Sources.** A node, a `Parameter`, a node returning one, `query(node)` and
  `conditional(...)`. A setter, the records of a table of metadata (whose input's
  annotation says what they are read into), a transform (compose them in one function)
  and anything else are refused with `TypeError` when `transform` is called. The function
  must be callable.
- **In the graph.** It is an attribute of the input (`Input::transform`, which has the
  `text`: the function's `__qualname__`, or for a lambda its source, found with `ast`,
  else `lambda`; at most 60 characters), not a binding or a node of its own: the binding
  and its edge are those of the source, and nothing in the engine knows of it. The input's
  annotation is of what the function returns. The graph view shows the input as
  `name: type  · via text`, `plexure show` as `name=source via text`.
- **Running.** The worker has the functions (`node_transforms()`, by node and input) and
  applies them in the consumer's run, just before its function is called, on its thread,
  to inputs which were given something (not to one a conditional binding gives nothing).
  The result is not kept apart. An exception fails the run with "the transform of input
  `name` failed", caused by the exception. Browser nodes do the same in Pyodide.
- **Keys.** Like the code of the node, a transform is not part of cache keys. The
  fingerprint of a `persist` node has its text (see "Database").

### Overrides
`@bind(exact=override(solve, method="exact"), fast=solve)` gives `exact` the result of
`solve` as if `method` were `"exact"`, whatever the user set, and `fast` that of `solve`
with the user's values: the same node, under other values, not a copy.
- **Names and values.** `override(node, **values)` (`Override` in the binding) names
  parameters as `plexure show` and `set` do: an explicit parameter by its name, an
  implicit one as `node.input` (passed as `**{"solve.steps": 10}`). Each has to be one the
  node depends on with some choice of branches; the error of one which is not lists those
  it depends on. A value is a Python value of the parameter's type, stored as the text it
  would be entered as (of choices the label; an enum member or its name, a
  `Literal` value); one of another type, or which the limits of an explicit parameter
  refuse, is an error when the node is made. `override(node)` without values, of
  something else than a node (a transform: write `transform(override(...), f)` instead),
  or of a node returning a `Parameter` is a `TypeError`.
- **Not allowed** (`GraphError::BadOverride`, a `ValueError` when the node is made): of an
  input not bound to a node (also conditional ones), in a browser node, and of a parameter
  which a node deciding a conditional binding, a node defining a parameter or the key of a
  table of metadata upstream depends on: what those decide could not be known from the
  graph. A parameter which is the condition of a conditional binding upstream may be
  overridden: the branch its value chooses is known.
- **In the graph.** The overrides are an attribute of the input (`Input::overrides`:
  parameter and text, ordered by parameter), and its edge is an `EdgeKind::Override`
  edge: like a data edge it orders, the node waits for its source and gets its result,
  and it is upstream, but it does not pass the overridden parameters (`Passes::Overridden`):
  the parameter set of the node through it is that of the source with the overridden
  values (whose branches are chosen by them), less the overridden parameters. So a node
  taking `solve` through `exact` only does not depend on `method`; one also taking it as
  `fast` does. The graph view shows the input as `exact: float  · method=exact` (before a
  transform's `· via`), `plexure show` as `exact=solve with method=exact`, and the edge's
  kind is "override", among "Data" for highlighting.
- **Computing.** The engine computes the source in a **hidden context** below the context
  of the node taking it, which sets the overridden values (see "Contexts"). So results are
  shared: `solve` for `method="exact"` is computed once whether an override, a tab with
  fixed values or a scope asks for it, and what `cache` or `persist` keep of it is found
  by each of them.
- **Keys.** The overridden values are not columns of the node taking the input; the
  fingerprint of a `persist` node has them (see "Database"), so changing one is another
  fingerprint.

An input can also be bound to all stored results of a node, with
`@bind(all=query(experiment))`; see "Queries".

Nodes can also let the user set parameters by selecting in their results; see "Selecting from
results".

## Libraries of nodes
A file which calls `plexure.library()` at its top level, before its first node, is a
**library**. Its `@node()` functions are declarations: they are functions as usual, but not
in the graph. A library is not opened by itself: the file browser leaves it out (it looks
for a line `plexure.library()` which is not indented, without importing), and loading it
fails saying so.

`plexure.Input()`, as in `@bind(data=plexure.Input())`, is an input which is to be
connected: it is no parameter.

```python
spectrum = signal_lib.spectrum.with_inputs(data=record)
```

- `node.with_inputs(name=None, **inputs)` adds a new node, computing the same function, with
  `inputs` bound to anything `bind` takes (also `transform`, `override`, `conditional`...).
  It does not change an existing node, so the graph stays acyclic by construction.
- **What comes with it**: everything upstream of the node inside the library (nodes,
  parameters, nodes it sets or draws on its images), and nothing else of the library. So a
  node of a library is in the graph only if a `with_inputs` uses it or something which takes
  it. Binding to a node of a library as it is, without `with_inputs`, is refused.
- **Inputs by name**: a name given to `with_inputs` is the input of that name of the node
  used, and every `plexure.Input()` of that name upstream of it. A name which is neither is
  refused. (`name` itself cannot be connected this way.)
- **Not connected**: a node with an input still unconnected is disabled (see "Disabled
  nodes"), saying "not connected"; it is no error.
- **Names**: the node is called `module.function`, the module being the library's, or what
  `name=` says (no `=`, `/`, `\` or surrounding spaces). A second use has to say `name=`.
- **Sharing**: uses share an upstream node as long as nothing it takes differs. A use which
  needs its own gets a copy, `NAME.function`, and has to have `name=`. Using explicitly a
  node which so far only came with another, with the same inputs, is that node.
- **Within libraries**: nodes of one library are bound to each other as usual. A library may
  use another with `with_inputs`, whose node its own may then be bound to; that is declared,
  not added, until the library's node is used.
- `with_inputs` also works on a node of the graph, to have it again with other inputs; only
  that node is added.
- A library beside the script is watched like the other modules of the project, and browser
  nodes get its sources; an installed one is not watched, and its package's sources are sent
  to browsers too.

## Named workers
A file's nodes are computed by one Python process, its **main worker**, unless they name
another: `@node(worker="NAME")` (keyword only, a non-empty name) computes a node in the
worker of that name, which every node of the name shares. A node has one worker. It is
meant for code which may bring its process down, such as a native library with a fault:
only that worker is lost. `worker` cannot be combined with `browser=True`. The graph marks
such a node with ⚙.

- Every worker imports the whole file, so module globals are not shared between workers,
  and what the file does on import (loading a model, say) is done once in each.
- A named worker is started when a run is first for it. It has to find the nodes the main
  worker found (the file may have changed meanwhile), or its runs fail and ask for a reload.
- The result of a node in another worker is **copied** to the worker which takes it. What
  can be copied is what browser nodes can be given: `None`, `bool`, `int`, `float`, `str`,
  `bytes`, lists, tuples, dicts, paths, enums, named tuples, pydantic models, NumPy arrays,
  Polars data frames and PIL images, at most 256 MiB encoded. Another value (a
  `Gst.Pipeline`, a model object) fails the run which takes it, naming both workers: give
  the two nodes the same `worker`. A copy is not the object: a change to it stays there.
- **A named worker which exits** fails the nodes it was computing and those whose results it
  had, saying how it exited. The main worker and the other named ones go on; results
  already computed elsewhere from a lost one stay. A failed node is not run again by
  itself: it runs in a new worker once its values change, or when recomputed. The main
  worker exiting ends the session's computing as before, named workers included.
- A reload replaces all of them. Shutting down a session (the power button) ends all of
  them; its tooltip has the memory of each. The limit of runs at once is for all together.
- A plugin's view asks the worker which has the result it shows.

## Nodes in the browser (Pyodide)
`@node(browser=True)` (keyword only, default `False`) makes the web UI compute a node in
the browser, with [Pyodide](https://pyodide.org). It is meant for quick interactive post
processing, such as filtering data and drawing plots, of what the server computed. The
native UI ignores it and computes all nodes itself.
```python
import polars as pl
from plexure import bind, node

@node()
def measurements() -> pl.DataFrame: ...

@node(browser=True)
@bind(frame=measurements)
def selected(frame: pl.DataFrame, low: float = 0.0) -> pl.DataFrame:
    return frame.filter(pl.col("x") >= low)
```

Only browser nodes can be bound to browser nodes; binding another node to one is an error
when the file is imported. Browser nodes can be bound to any node and parameter. A
browser node cannot be shown by a plugin either, as browsers run no plugins.

**Installing.** Pyodide is not distributed with Plexure. The Plexure wheel (that of the
Python which runs the files, `$PLEXURE_PYTHON`) has Plexure built for Pyodide and
`pyodide.json`, which pins the files of Pyodide and of its packages by their SHA-256.
- `plexure pyodide fetch` downloads them from Pyodide's distribution on jsDelivr, or from
  `--url`/`PLEXURE_PYODIDE_URL` (the index settings of pip and uv do not apply), checks
  them and keeps them in `$XDG_CACHE_HOME/plexure/pyodide` (`~/.cache/…`). Nothing is
  downloaded otherwise.
- `plexure pyodide fetch --show-urls` prints the links, to download them oneself;
  `plexure pyodide fetch --from DIRECTORY` then takes them from there. Downloaded files
  have to have the pinned hashes. Packages may be left out of a directory
  (with a warning, and out of the lock file; scripts importing them fail in the browser), but
  not the runtime; downloads are all or nothing. Those of a directory may be of other versions: of
  Pyodide (read from `pyodide.asm.mjs`) or of packages (from the wheel's name; one wheel
  per package). They are taken, with a warning if the version is not semver compatible
  (older, or the first non-zero number differs), if a wheel is built for another ABI, or if
  a dependency is missing. A file said to be of the pinned version has to have its hash.

The nix package includes the whole distribution, assembled when it is built.
`PLEXURE_PYODIDE=DIRECTORY` uses another copy of a whole distribution. Everything is served
by `plexure web`, so browsers need no internet access. Without Pyodide, browser nodes fail
saying what to do; the others work.

**Whether the browser computes.** The session settings of the web UI choose, for browser
nodes:
- **Off**: the server computes them like any other node, in the Python worker. Their
  restrictions on bindings still apply;
- **One worker** (default): each browser tab computes them in a web worker;
- **Two workers**: like one, and each tab also keeps a spare (see "Reloading" below).

It is chosen for the session, like the theme: all browser tabs follow, and it is kept
(see "Keeping state"). Switching computes the browser nodes anew in the other place.

**What the browser runs.** Each browser tab that computes them starts its own Python (in a web worker, only
for graphs with browser nodes), which imports the **whole file** and the modules it
imported from its directory (and below), as they were when the server loaded it. So:
- everything imported at the top level has to be there in the browser too. Import what
  only the server has inside the functions that need it;
- module level code runs in the browser as well, where there are no other files, such as
  data files next to the script;
- modules of the directory only imported inside functions are not there;
- **those sources can be read by anyone who can open the page.**

The browser has Python 3.14 and, if imported, NumPy, Pillow, Polars (1.33), pydantic and
matplotlib, in the versions of that Pyodide. Other packages, plotnine among them, are not
available. The nodes have to be the same as on the server, which they might not be if the
file defines them depending on the platform. `print` goes to the browser console, and `logging` to the Logging view too.

**Results are per tab.** Parameter values are shared by all tabs as usual, but each tab
computes the browser nodes itself, and their results, tables, images, plots and values
never leave it. Pyodide has no threads, so a tab computes one browser node at a time, and
while it does, its browser tables and images do not load more. A stale run is not stopped
and delays the next one; runs that became stale before starting are skipped. A tab in the
background may only carry on once it is shown again.

**Reloading** the file replaces each tab's Python, which takes some seconds. To make this
quick, with **two workers** tabs keep a **spare** one ready: once its Python has imported the file (right away, if it already has), a tab starts
another which also imports, ahead of time, the libraries the sources name (also inside functions), but not
the file or its modules. That one imports the file on the next reload (or when another
file with browser nodes is chosen), and a new spare is started. The first load, and a
reload before the spare is ready, take as long as starting Python does. The spare costs
memory: a few hundred MB with NumPy, Polars and matplotlib. Since libraries are already
imported in it, setting environment variables for them in the file has no effect after a
reload. It is dropped when fewer workers are chosen, or when no file with a Pyodide worker is
left. The server itself
(`/state.json`) gives browser nodes the state `browser`.

**Sending inputs.** Results of other nodes that browser nodes need are sent to each tab
that computes them, once per result, as large as they are (at most 256 MiB each). Only
these can be sent, also nested in each other:
- `None`, `bool`, `int`, `float`, `str`, `bytes`;
- `list`, `tuple`, `dict` (not subclasses of them);
- enums and flags, named tuples and pydantic models, rebuilt from the classes the browser
  imported, which have to be defined at the top level of a module. Models are not
  validated again;
- NumPy arrays and scalars (not of objects, and not subclasses such as masked arrays);
- Polars data frames;
- PIL images.

Anything else (such as torch tensors, figures or other objects) makes the browser node
fail, saying what could not be sent. A value used in several places arrives as copies.

In the browser, Polars 1.33 fails to export filtered, sorted or sliced string columns to
the oldest Arrow layout (`compat_level=pl.CompatLevel.oldest()`).

## User interface
Below a toolbar, the graphical user interface consists of dockable tabs (see "Layout"):
- The **graph view** shows the graph structure in a layered layout (like a node editor, see
  "Layout of the graph"): an edge goes from a node to the parameter it defines, whose box is
  between the node and those bound to it. Box positions are editable. Browser nodes (see "Nodes in the browser") are
  marked with part of the Pyodide logo at the left of their header, with a tooltip.
- The **Control** tab shows four sections one below the other: **Scopes**, the tree of
  scopes (see "Scopes"), **Parameters**, an input table
  (see "Input table"), **Nodes**, an output table (see "Output table"), and **Tabs**, the
  result tabs (see "Scopes").
- The **Runs** view lists what is waiting to be confirmed, what is running and what has
  run (see "Runs").
- The **Statistics** view lists what the runs which ended took, per node (see
  "Statistics").
- The **Logging** view shows what Python logged (see "Logging").
- The **Journal** view has the notes written on results (see "Journal").
- The file browser (see "Choosing files").
- A tab per opened data frame, image, plot or structured value (a "document"). Every
  tab but the sidebars (Control, the file browser) has a fullscreen button (⛶, shown while the pointer is over it; 🗕 ends it) in its
  top right corner, and the F key does the same while the pointer is over it or it is the
  active tab of the group last clicked in, unless text is being edited. Escape ends it too.
  Fullscreen shows only that tab, over the whole window with no toolbar, and in the
  native app makes the window fullscreen. A browser cannot do that without a gesture on
  the page, so the web UI fills the page. It is not remembered, and ends when the tab closes. Tabs which scroll keep their scroll bars.

The titles of the tabs of the file browser (📁), the graph (🔀), Control (☰),
Runs (⏳), Statistics (📊) and Logging (📜) start with an icon. The tabs of data frames, plots, images, values and texts are
titled with the icon of the button which opens them (see "Layout") and the name, such as
"📋 frame".

Clicking a node or parameter selects it: its name in the live output view, or its box in
the graph view (an implicit parameter: its row in the node's box). A plain click makes it the
only one selected; clicking the only one selected clears the selection. By default only the selection
itself is highlighted (see "Selecting several boxes" for more than one). What is related to it is highlighted too while
**Highlight related** (💡, off at first) is on. Next to it, **Highlight settings** (⚙) opens
a popup saying what that includes. Both are in a bar at the bottom of the graph view and
again in one below the tables of the live output view; the two bars show and change the
same state.

Hovering an edge in the graph view draws it thicker, with both ends outlined, and shows
a tooltip: the name of its kind, the two ends (with the input's name), a sentence of what
it does (`EdgeKind::describe`, the only place with these texts) and, for a branch not in
use, which value of the condition it is for. Boxes win over edges. Clicking an edge keeps
that shown, in a frame at the bottom left of the view, until something else is clicked, Escape
is pressed or the graph changes.

**Stored results and tables of metadata in the graph view.** The box of a `persist` node has a
last row, `🗄 results · NODE@VERSION` (the name of its table without the script), with an output
port of its own: the edges of `query(node, "history")` start there, since what the consumer gets
is what is stored, not the result. Hovering it says which table and, where persistence is off,
why; clicking it shows the stored results as a table tab, as the "Stored" button of the outputs
does (only where there is a table to show).
Each table declared with `@metadata` is a box of its own, in the colour of the database, with the
class name and 🗄 in its header and a row for each key parameter (`key NAME`), for the shape field
(`field: Rectangle  · shape`) and for each other field. Edges go from each node which edits it
(`@image(annotate=Table)`) into the header and from the header to each input which queries it.
The box is in the column after the last node which edits it (the first if none does), and the nodes
which only query it are after it; one which edits and queries it is not, so that edge goes leftwards,
round the boxes between. It can be moved like other boxes, and clicking it selects it:
with "Metadata queries" among the edges to highlight, the editors are upstream and what queries it
downstream, and a node's highlighting passes through the tables on the way. The selection and the
places of the boxes are kept per file.

The bar of the graph view also has a "↺" button, "Reset view", which shows the whole graph
again after panning or zooming, a "⊞" button, "Reset graph layout" (see "Layout of the
graph"; with two or more boxes selected it is "Reset layout of selected") and a lock, "🔓 Lock
layout" / "🔒 Unlock layout" (see "Selecting several boxes"). Resizing the tab, or restarting in a window of another size, keeps the
zoom and the top-left corner of the graph; more or less of it comes into view on the right and below.

The settings are:
- **Direction**: "Upstream" (green), everything the selection depends on, directly or
  indirectly; "Downstream" (violet), everything that depends on it; or "Both" (the
  default). Each has its color, more subtle than that of the selection.
- **Edges followed**, each type on or off by itself:
  - "Data" (on at first): from a node to those bound to its result, also through an
    override (see "Overrides").
  - "Parameters" (on at first): from a parameter to the nodes it is an input of. An
    implicit parameter is related to its node in this way; nothing is upstream of it.
  - "Parameter definitions": from a node to the parameter it defines (see "Parameters
    defined by nodes").
  - "History queries": from a node to those querying its history.
  - "Metadata queries": from a node which edits a table of metadata to those querying it.
  - "Overlays": from an overlay node to the images it is drawn on. It is only followed at
    one end: those images are downstream of the overlay node, but what is computed from
    them is not.
  - "Setters": from a node to the parameters it sets with `setter`.
  - "Row selections": from a node to the parameters `@select` sets.

Highlighting follows chains of edges of any of the chosen types, and nothing else. Either
way, what is upstream of a node has that node downstream.

### Input table
Per parameter a row with its name and its input. Hovering the name shows the type in full,
any limits and the description (see "Documentation"). Beside the input of a path is the
button of the file picker (see "Paths"), and with `keep_recent` that of the recent values
(see "Recent values"). Hovering a path shows all of it.

"↺ Reset", at the right of the title, gives every parameter its current default again (in
a scope below another one it takes every value from above, see "Scopes"). A parameter
without a default keeps its value. In the main scope it clears the selected rows of data
frames too. It is disabled while there is nothing to reset, and it asks for no
confirmation.

### Output table
Per node a row, in four aligned columns:
- its name, with its docstring on hover (see "Documentation");
- its value as text, cut off if it does not fit (a further line counts as not fitting).
  While it is computed there is a spinner, and if there is no value the row says why.
  Empty for a data frame, image, plot or structured value;
- a button which shows the result in a tab: for a data frame, image, plot or structured
  value (see "Supported data types"), and "Show text" (🗗) for a value which is cut off;
- a "…" button which opens a menu with everything else.

The two columns of buttons are at the right of the view, so that the value has all the room
in between. Long names are cut off before the value gets narrower than a few words; in a
view narrower still, it scrolls sideways.

The tab of "Show text" is titled "🗗 <node>" and shows the whole text, wrapped and
scrolling. Texts are cut off after 10000 characters. It behaves like the tab of a
structured value. Why there is no value, such as an exception, has no such button.

Where nodes define parameters (see "Parameters defined by nodes"), the "Parameter nodes"
toggle at the right of the title shows their rows. It is on by default and kept across
restarts. While it is off, such a node still has a row if it failed, was cancelled or
needs confirmation. The graph view always shows them.

A ⚙ button at the right of the header "Nodes" opens a menu with a checkbox for each of the
items a row can have to the right of the value, in this order: the icon of the cache state
(⚡), the icon of the database state (🗄), the button which shows the result (or stops,
confirms or runs the node), and the buttons "Recompute", "Show stored results", "Clear
stored results" and "Debug display". By default only the button showing the result is
there. The menu stays open while choosing and closes by clicking outside it. The choice is
kept across restarts, in the global state (not per file). A button which is not chosen is an
entry of the menu of the node (and one which is chosen is not), so everything stays
reachable.

The two icons show the effective state of the node: ⚡ where it has `cache`, 🗄 where it has
`persist` and persistence is not off (see "Caching and persistence"); neither while debug display
is on for the node in the scope shown, as then nothing is cached or stored. Their tooltip says so, and where
the shown result came from. Nodes to which they do not apply have no icon, and the other
items keep their columns.

The menu of a node has:
- its warnings, each with a warning symbol. The "…" of a node with warnings is outlined and
  drawn in the warning color;
- its return type, in full;
- for results shown by a button, a short preview (such as the size of a data frame);
- for nodes with `cache` or `persist`, information about the results (see "Origin, recomputing
  and clearing");
- the entries "Recompute", "Clear stored results" and "Show stored results", the latter two
  only where they apply, and "Debug display" (see "Debug display"), and the button which
  shows the result, unless the row has them (see above). Choosing one closes the menu, as
  does clicking outside it.

### Debug displays in the output table
Under the row of each node with debug display on in the scope shown (on there or in a scope
above it, see "Debug display") in Nodes are rows of what it displayed there:
- a row "🐞 displays (N)" with the number of values kept and a 🐞 button which shows all of
  them in a tab (see "Showing it"); the button is there once the node displayed something;
- then one row for each value, in the order they were displayed, with its label, its text as
  an output row shows it (cut off if it does not fit, with all of it on hover), and the
  button of its kind where it has one: a table 📊, an image 🖼 or a plot 📈, which opens
  that table, image or plot in a tab below the scope shown, as the buttons of results do;
- a last row "(+N not kept)" if values were not kept (see "What is kept");
- instead of the value rows, why there is nothing to show, such as "Waiting for the node to
  run…".
There is no separate section.

### Layout of the graph
The graph is laid out in layers, left to right, with no more edge crossings than can be had
cheaply (a layered, "Sugiyama" layout, `plexure-ui/src/layout/`):
- A node is in a layer after what it takes from. A table of metadata is after the nodes
  editing it and before those which only query it. An explicit parameter is in the layer
  before the first node which uses it (and after the node defining or setting it), so its edges
  are short; one used far apart has a long edge. Parameters are against the right of their
  column, next to their nodes.
- Every edge drawn counts for crossings, those which do not order the computation (editing and
  querying a table, feedback, branches, what is shown on another node) too. The order of the boxes
  in a layer is chosen to reduce crossings, taking the rows of the input an edge arrives at into
  account, and the boxes are put so that edges are straight where they can be.
- An edge over several layers runs as a smooth curve through the gaps left for it between the
  boxes, not across them; one going backwards goes round them.
- The place of every box is kept (per file, also when the user did not move it). A reload (or
  a change of the file) places only what is new: kept boxes stay, and a new one is where the
  layout puts it, moved down past any kept box it would overlap. A box which is dragged keeps
  the place it was dragged to, and the edges of it are run through the gaps again.
- "Reset graph layout" in the bar of the graph drops every kept place and lays the whole graph
  out again, previews which are open (as boxes in the layer after their node) too, and shows all of it.

#### Selecting several boxes
The selection is a set of boxes (nodes, explicit parameters and tables, and the rows of implicit
parameters, which cannot be moved) with a **primary**, the one selected last. All are drawn
selected and move together; what is highlighted besides them (Highlight related) is what is related to the
primary only, and the views which follow the selection follow the primary.
- Shift or Ctrl (Cmd on macOS) and a click adds a box, which becomes the primary, or takes it out
  if it is selected (the primary is then the last of those which remain). A click on empty space
  clears the selection (not with Shift or Ctrl held), and so does Escape, and Ctrl+A (Cmd+A) selects every
  box, both while the pointer is over the graph and no text is being edited.
- A drag on empty space pans. With Shift held it draws a rubber band instead, and the boxes it touches
  are added to the selection when the button is released (the view does not pan).
- Dragging a selected box moves all selected boxes by the same offset, and each keeps its place. Dragging
  a box which is not selected selects it alone (with Shift or Ctrl held, in addition to the others)
  and moves it. An open preview moves with its node; previews are not selected, but can still be
  dragged on their own.
- Right-clicking a box opens a menu with "Reset layout of selected" (a box which is not selected is
  selected alone first). It, and the bar's "⊞" button when two or more boxes are selected (it then says
  so), forget the kept places of the selected boxes only and lay them out again around everything else, which stays
  where it is; open previews of selected nodes are put next to their node again. With one box selected or
  none the button resets the whole graph.
- The **lock** (🔓/🔒 in the bar, off at first, one for every file, kept) stops dragging from moving boxes:
  a drag on a box pans the view like one on empty space. Selecting (also with Shift and the band), previews and
  both resets keep working.
The selection with its primary is kept per file; boxes which are not in the graph any more are dropped.

### Layout
By default the graph is in the **main** area, Control in the **right** area,
Runs and Logging in the **bottom** area below the graph (as two tabs, Runs in
front; Statistics, Jobs and Database, when shown, are further tabs of it), and the file
browser, when open, in the **left** area. A panel which is opened goes to the bottom area
beside the tabs there, or makes one below the main area if there is none; a tab the user
moved stays where it is.

As in other docking interfaces, tabs can be dragged to reorder them, to move them into
another group, or to split a group in two; dragging the line between two areas resizes
them. Tabs can also float as a window inside Plexure (drag one out, or use "Eject" in its
context menu). Two tabs are limited:
- The graph cannot float: it marks the main area.
- The file browser is limited to the left and right: it has to be beside the main area,
  not above or below it, in a group with it, or floating. A drag that would put it
  elsewhere has no effect.

Every tab can be closed with its cross. The "View" menu shows and hides the file browser,
Graph, Control, Runs, Statistics, Logging, Jobs and Database (which return to where they are by default; the file
browser to the side and width it last had), and "Reset tab layout" restores the default
layout, keeping what is open. Without the graph, the main area is where the data frames,
images, plots, values and documentation are; if there are none, the other tabs take its
space, until one is opened.

Data frames, images, plots and values open as tabs of the main area (the group of the
graph), in front. They are opened with "Show table" (📋), "Show plot" (📈), "Show image"
(🖼) and "Show value" (🔍) buttons, which have only the icon, with the name as tooltip. A
button is pressed while its tab is open. Clicking it
again closes the tab if it is in view, and brings it to the front if it is hidden behind
another one. A tab whose node is gone after a reload stays, saying so.

### Values per tab
A table, image, plot or value tab is a **leaf scope** (see "Scopes"): it shows its node
from a context of its own, which takes every value from a scope and the scopes above it
and sets nothing. A tab **follows** the selected scope (of Control) or is **pinned** to
one. One node can so be seen with other values side by side (the same plot for two
`method`s, say), by pinning tabs to scopes with those values. Tabs of stored results
always follow; those of what a node displayed follow or are pinned.

- **Following** is the default: the tab shows its node in whatever scope is selected, and
  changes with the selection. **What is done in a following tab is done in the selected
  scope**: selecting a row sets what it selects there, a plot's setter too, and so
  Recompute, Confirm and Run act there.
- **"📌 Pin"** in the bar at the top of the tab keeps it in the scope selected now,
  whatever is shown later; again, the tab follows the selected scope again. It is there
  while there are several scopes or parameters.
- **"📌 Pin values"** beside it has the session make a scope below the tab's scope, which
  sets the values the parameters the node's result may depend on (whichever branches are
  chosen) have in the tab, and pins the tab to it: the tab stays as it is when the scope
  above changes. It is there while there are such parameters and the tab is not pinned to
  such a scope already. The new scope is named `pinned N` (the first free number) and is
  not selected.
- A tab pinned to a scope made so, and not renamed since, says in its bar what that scope
  sets, with an ✏ button which selects it: its values are edited like those of any scope
  (see "Scopes"). See "Scopes of the session" for when such a scope goes.
- **What is done in a pinned tab is done in its scope**: selecting a row (see "Selecting
  from results"), what callbacks of an interactive plot set (`setter`), Recompute, Confirm
  and Run, and so it reaches the other tabs of that scope too. Editing metadata
  ("Annotations" of an image tab) edits the records of the key values the tab has,
  whatever its scope.
- **Which tab the outputs open.** The buttons of Nodes open, show and close the following
  tab of a thing; a pinned one stays as it is, and they open another beside it. Pinned tabs
  are reached from the Tabs section of Control. "Pin to scope…" (of a following tab) and
  "Move to scope…" (of a pinned one) in the context menu of a tab pin it to another scope,
  and so does dragging it from the Tabs section onto a scope of the tree. Nothing is below
  a tab. Deleting the scope a tab is pinned to moves it to the scope above (see "Scopes of
  the session").
- **Once per place.** A tab which is unpinned while another tab of the same thing follows,
  or pinned or moved to a scope where one of the same thing is open already, closes, and
  that one is brought to the front.
- **Titles.** A result tab has a short title: its icon and the node; a pinned one also
  ` · scope` (the scope's own name, while there are several scopes), else ` 📌`; and ` (k)`
  to tell duplicates apart which have no other mark: `📈 spectrum · pinned 1`. It is cut at
  40 characters with "…". Hovering the tab shows everything: the node and what it is
  (table, plot, image, value), `Pinned to scope: Default/tuning` (the path) or "Follows the
  selected scope", of a scope made by "Pin values" `Its values: frequency=2, method=fft`,
  and `Duplicate 2 of this result`. Sort, zoom and plot settings are the tab's, the same in
  every scope. The context menu of the tab has a field "Title" (Enter applies) and "Reset
  title": a title the user gave replaces the name of the node, and the marks stay. It is
  kept with the tab across restarts; "Duplicate tab" does not copy it. Panels and plugin
  tabs keep their titles.
- **Colours.** A pinned tab has a background tinted with the colour of its scope (a hue from
  its id, shown as a dot before the name in the path above the parameters) while there are
  several scopes; others have none. Only the tab itself is tinted, not its contents.
- "Duplicate tab" (🗐 in the bar, or in the context menu of the tab) opens another tab of
  the same thing, pinned to a new scope like that of "Pin values", with the values in
  effect in the first, to change them there. A duplicate of a tab which has such a scope
  gets one beside it, not below. Tabs of one thing are told apart by a number. **Closing a
  tab drops its pin**; opened again it follows.
- What does not depend on the values a scope sets is shared with the scopes above, not
  computed again.
- The bar of every result tab, also of one with no parameters, has Recompute, Confirm when
  the node waits for that there, and Run when it was cancelled there.
- Tabs are kept per file across restarts and reloads with the scope they are pinned to (by
  id, see "Keeping state"). A tab whose scope is gone is pinned to the scope shown.

### Scopes
The scopes of the session (see "Scopes of the session") are shown and edited in the Scopes
section of the Control tab. The UI keeps only which scope it **shows**, saved with the file;
the tree is the session's, the same in every UI.

- The **Scopes** section is closed at first, and its header says which scope is shown
  (`Scopes · Default/tuning`), also while it is closed. Each of the four sections opens
  and closes by its header (and its arrow); which are open is kept with the global state.
  The buttons of Parameters ("+ Scope", "↺ Reset") and of Nodes (⚙, "Parameter nodes") are
  at the right of their headers.
- Open, it shows the whole tree of scopes (single scopes do not collapse), each with a dot
  of its colour (the one its tabs are tinted with), the one shown strong; a click shows a
  scope. Siblings are sorted by name. Tabs are not in the tree (see "Tabs" below).
- A scope is moved by dragging it onto another scope (onto one below it, onto its parent or
  next to a scope of its name is refused: it is not marked as a target); dropping between
  rows does nothing.
- The context menu of a scope has "New scope below" (asks for its name in a row below the
  scope: left empty, `scope N`; not one a sibling has; "Create" or Enter makes and shows it,
  "Cancel" or Escape nothing), "Rename" (a field in its row), "Move to…" (below another
  scope or "Top level") and "Delete scope" (refused while a job uses the scope: disabled,
  with the jobs named). "+ New scope" below the
  tree makes one at the top, and "+ Scope" in the header of Parameters one below the scope
  shown.
- The **Tabs** section (open at first) lists the pinned table, image, plot and value tabs of
  this UI, each with a dot of its scope's colour and its title (see "Values per tab"), in
  the order of the tree and by title within a scope; the scope's path on hover, and the tab
  in view strong. The tabs of other UIs are not shown, nor are following ones, which the
  outputs open. A click brings a tab to the front, dragging it onto a scope of the tree
  moves it there, and its context menu has "Move to scope…" and "Close". Without pinned
  tabs it says so.
- While there are several scopes, a line above the parameters says which is shown ("Values
  of Default/tuning").
- Each parameter's control says which of **three things** the scope shown does, also while
  there is only one scope: it **takes the value from above** (that of the nearest scope above
  which sets it, else the default), says there is **no value** (which keeps what depends on
  it from being computed), or **sets one**.
  - A dropdown (choices, flags and `bool`) begins with "Unset" and "Use parent: X" ("Use
    default: X" where no scope above sets it); picking a value sets it, also the one which
    was inherited. It can be opened in every state.
  - Any other field has a button beside it, which shows the state and opens a menu of
    "Set a value", "Unset" and "Use parent: X" or "Use default: X". While inherited the
    field shows the value in effect and is disabled. "Set a value" gives the field what it
    had before it was unset or inherited (kept while the UI runs, not saved), else the value
    in effect; without either it is empty and has the keyboard focus. Typing into a field
    which is unset sets it.
  A value from a scope above says so beside the control, with its path ("from
  Default/tuning"), and while there are several scopes one which no scope sets says
  "default". "↺ Reset" has the scope take everything from above. A parameter which is not in
  use (see "Conditional bindings") has its whole row dimmed. Of a parameter a node has not
  said anything about yet, or returned `None` for, only what the scope sets can be taken
  back. A value which is set otherwise, as by selecting a row, is set in the scope.
- The outputs show the nodes as computed with the scope's values, and what is done there
  (Recompute, Confirm, Run) is done in the scope. A tab follows the scope shown unless it
  is pinned to one (see "Values per tab").
- Debug display is turned on for a node in the scope shown (see "Debug display"), and holds
  below it; where it is inherited the entry is disabled, saying where it was turned on.
  The browser nodes computed by browsers are of the main scope.
- Which scope a UI shows is its own: two UIs of one session can show different ones, and
  what one changes in a scope the other sees at once. A scope which is deleted or not there
  after a reload is replaced by the main scope. The command line addresses scopes by path
  (see "Command line").

### Journal
A **note** is Markdown the user writes on a result: "📝" in the bar of a result tab, or
"Add note…" in the menu of a node which has a result, opens a window to write it in
(Ctrl+Enter saves). A note keeps the node's name, the time it was made and the values all
parameters upstream of the node have at that moment, whichever branches are chosen, by
label and type; a parameter without a value is kept as such. No picture of the result is
kept.

The **Journal** view (View, "Journal") lists the notes of the file, the newest first, with
their values, and renders their text like the documentation. Each can be edited (its text
only) and deleted, after a confirmation. It reads the database when it is shown and after
a change (🔄 reads it again).

Clicking the node of a note opens it with those values: Plexure makes a scope below the
selected one which sets them, as "📌 Pin values" does, and opens a tab of the node pinned
to it (see "Values per tab"); one made before with the same values is used again. A node
which has no tab of its own (text only) has that scope selected instead, so that the
parameters show the values. The scope goes when nothing of a UI uses it any more. What
cannot be restored is said under the note: the node or a parameter which is gone, a value
which is no longer one of the choices (left to the scope above), and a parameter which is
new (it takes the value of the scope above). A note whose node is gone stays and cannot be
opened.

Notes are kept in the database of results (`plexure_notes`, a row per note with the script;
made with the first note, also without `persist` nodes), so they are the same for every UI
and stay across restarts. Writing them is not restricted to those who may change the root.

### Runs
The Runs view is a table with per row the node, its status, the time of day the run
started (in the time zone of whoever looks: of the browser in the web UI, of the system in
the native UI and on the command line; the times of log records likewise, and `--json` has
them as `started_ms` and `time_ms`, milliseconds since the Unix epoch), how long it took
and the parameters upstream of the node, as `name=value` with the values as they were
entered when it started (`unset` without one; long values are cut off, and hovering shows
all of them). First come the calls waiting to be confirmed (with a "Confirm" button), then
what is going to run without the user doing anything: the calls "queued" for a free place,
in the order in which they get one, then the nodes "waiting for" a node upstream, upstream
first (also one which itself waits to be confirmed). Then the runs underway and then those
which ended, each with the latest first. What is still to start is listed once for every
call, of every context, without a start and a duration; nodes missing a value, those
downstream of a failure or a cancelled run, idle lazy nodes and those a browser computes are
not listed. `plexure runs` lists these too (`upcoming` with `--json`). A run underway has a spinner, for some a progress bar and a "Cancel" button, and
says if it is stale or "cancelling…". Hovering its node says where it is: which worker it
was sent to, how long ago, and for which context: the parameters, a scope, a tab with values
of its own, a context of the command line or a job, or an override of one of those (so
that a run which never ends can be traced to what asked for it). `plexure runs` and
`plexure status` say the same in a parenthesis.

A reload gives the file a new worker, and what was underway for the old one is over: it is
ended as interrupted and computed again by the new one, so a reload always starts from
nothing in flight. While runs are underway the session now and then (every few seconds)
asks the worker which runs it has. A run which was sent before the question and which the
worker does not know is **lost**: its request or its answer went missing. It is ended with
a warning in the log and computed again, so a node does not stay running for good. There
is no timeout: a node may run for hours, and a worker which is alive but stuck shows in the
hover above, not as a lost run.

### When something does not finish

`plexure diagnose` and the "Diagnose" button of the Runs view (in a window, with "Copy
report" and "Ask again") make a report, which needs no tools on the machine and no
network. For every file the session keeps it has:

- the runs at once allowed and how many are queued;
- the runs underway: node, scope, when each started, which worker it was sent to (or
  that it is held back), whether it was told to stop or is outdated;
- what is queued or waits for what is upstream of it;
- the state of every node in every context;
- the last messages to and from the worker.

Then, for each worker process (also one still importing the file): its process id, the
runs it counts as underway, and every Python thread with its stack; the thread of a run
is named after the run and its node. A run which no thread computes is said to be so.
A worker answers on the thread which reads its requests. One which does not within 5
seconds (that thread is blocked too, or a native library keeps the interpreter to
itself) is said so, and is sent `SIGUSR1`, upon which Python prints the stacks of its
threads to stderr; the report has them. `kill -USR1 PID` does the same by hand, printing
to the terminal of Plexure (or the log file of a background session). Workers of browser
nodes in the browser are not part of the report.

The report contains names and lines of the code and paths of files. Nothing is sent
anywhere: copy it to pass it on.

To tell whether a hang needs two runs at once, start with `--max-runs 1`.

A run which ended is
- **done**;
- **failed**: hovering shows the error;
- **cancelled**, as the user asked;
- **discarded**: an input changed, or it was computed again, while it ran;
- **interrupted**: the file was reloaded before it was over;
- **lost**: the worker did not know it, though it was sent to it; it is computed again.

The runs of jobs (see "Jobs") are marked with 🔁; hovering names the job and the
combination. Only calls of functions are runs: a result found in memory or in the database adds no row.
Results are not kept for the rows. "🗑 Clear" forgets the runs which ended, for all browser
tabs. They are kept across reloads, but not across restarts; at most the latest 300. Each
file has its own, and the view shows those of the chosen file. In the web UI the runs of
browser nodes in the browser are listed too, only in the tab that computes them.

### Statistics
The Statistics view (📊, in the "View" menu, not shown at first) has a row per node which
has had runs, counting what the Runs view receives: how many ended **Done**, **Failed**
and **Cancelled** (and **Discarded**, a column only while there are some), and, of the
runs which were done or discarded (those which took the time of a result), the **Last**,
mean, **Median**, **Min**, **Max** and **Total** time. Runs of jobs and of browser nodes
count. The rows are drawn by the same table widget as the data frames: the "Columns" menu
hides and shows columns (and fits their widths), a click on a header sorts by that column,
again reverses, a third time gives the order of the node names (which it has at first), a
column is as wide as what is in view until its edge is dragged (a double click fits it
again), and the "Times" menu says how the durations are written (the same formats as the
durations of data frames, `1d 02:03:04.5` at first). The columns are as wide as their
contents and no column takes the space left; there are no row numbers and no data types in
the headers. The settings (hidden columns, order, widths, time formats) are the same for
every file and kept across restarts. A click on a row selects its node, as in the outputs
and the graph, with the same tints for what is upstream and downstream; selecting a node
elsewhere scrolls to its row. Nodes which are no longer in the graph stay, greyed, and cannot be selected.

The numbers are kept per file by the UI since it started: they continue when "Clear" in
Runs or its limit of 300 drops records, are not counted twice when a record is told again
(a reconnection, or showing a file again), and are not saved. "Reset" in the view starts
counting again.

### Logging
The Logging view shows the records of Python's `logging`, one line each with the time of
day, level, logger, the node being computed (if one is, in its thread) and the message.
Further lines of a message, such as a traceback logged with `logger.exception`, follow it.
Warnings are in the warning color, errors in the error color, debug records weak. New
records appear at the bottom, which stays in view unless scrolled away from.

Which records there are:
- everything from `DEBUG` up that **your code** logs: calls in the script and in modules
  in its directory or below (not installed packages, virtual environments among them),
  whatever the logger and without configuring anything;
- of everything else, such as libraries, what Python would log anyway: by default
  warnings and worse, more if the script sets levels.

Plexure adds no handler and sets no level, so the script's own handlers get what they
would get without it (and `logging.basicConfig` works), and what is printed to the
terminal does not change. Records of processes the script starts are not shown, nor is
what is printed.

The bar has "🗑 Clear", a ⚙ button and a sentence saying which records are shown, such as
"Showing Warning and above from solve and upstream in the Default/tuning scope" (cut off in a narrow tab,
with all of it on hover).

- "🗑 Clear" empties the log, for all browser tabs.
- The ⚙ button opens a popup with what chooses the records. It stays open while they are
  used and closes on a click outside it.
- "Debug", "Info", "Warning", "Error" and "Critical" show and hide the records of that
  level (other levels count as the one below them).
- "filter by logger" shows only loggers whose name contains the text, whatever the case.
  A logger named after the script (`getLogger(__name__)`) has the file's name without
  `.py`.
- **Follow selection** (on at first): while the primary of the selection in the graph is a
  node, only its records are shown, and the sentence names it. Records outside any node
  (import, the worker itself) are not shown then. A selected parameter or table filters
  nothing, nor does an empty selection. Unticking the box turns following off, so that
  everything is shown whatever is clicked, until it is ticked again.
  - "upstream" also shows the records of the nodes it depends on (data dependencies).
  - "this scope" shows only the records of the runs the selected scope shows now for those
    nodes, so that a run two scopes share counts for both. Records of a run which failed or
    which the scope does not show (no result yet) are not shown then. Records which do not say
    their run are shown anyway.
  Both are available while a node is followed.

The filters are kept (see "Keeping state"). The log is kept across reloads, but not
across restarts. At most 5000 records are kept, and messages are cut after 10000
characters. Each file has its own log, and the view shows that of the chosen file. In the
web UI, what browser nodes log in the browser is shown too, only in the tab that computes
them.

### Help, documentation and licenses
The toolbar's "Help" menu has "Documentation", which opens the user documentation as a tab
of the main area. It is the file `plexure/guide.md` of the Python package, so the wheel
is all one needs; `plexure docs` prints it. Keep it up to date with this specification:
it is a concise reference for users, not a tutorial, with examples that need no other
files and can be copied. It goes from the general to the particular: the idea, running
(with the user interface), nodes and parameters, data types and views, keeping results
and jobs, advanced features, the command line.

The tab has at its side, staying in view while the text scrolls, the **contents**: the
headings as a tree, a click scrolls there. Above them is the **search** field, which
Ctrl+F (Cmd+F) focuses while the tab is shown; in the web UI the browser's own search
then stays closed. It searches the text without regard to case and marks every match;
in place of the contents it lists the sections with matches, each with the line of its
first one, and says which match of how many is the current one. Enter and Shift+Enter
go to the next and previous match, a click on a section to its first; Escape clears.

The menu also has "About Plexure": a window with the version and commit,
Plexure's license and the license notices of everything it includes. The notices are
generated from the dependencies when Plexure is built; the wheel also has them as
`plexure/THIRD_PARTY_LICENSES.txt`, the nix package in `share/doc/plexure`.

### Dark and light mode
The toolbar's "Dark mode" button (🌙, pressed while dark) switches between the dark and the light theme. Until it
is used, Plexure follows the preference of the system or browser. The theme belongs to
the session: all browser tabs show the same one. It is also used for matplotlib figures
(see "Plots").

### Framerate and memory
The right end of the toolbar shows the memory used and the framerate.
- The **framerate** counts the frames drawn in the last second. The UI only draws when
  needed, so it is low while nothing happens: 1 while idle, for the memory use, also in
  the web UI and while watching for changes of the file. Spinners ask for some 30 frames a second,
  not as many as the screen could show, to leave the time to the computations.
  While it is **busy** it is shown in yellow below 30 and in red below 10. Busy means that
  every frame of the last second was wanted right after the one before (such as while the
  mouse keeps moving, or something animates); while idle, or only waiting for a timer (as
  with spinners), a low framerate says nothing and keeps its normal color.
- The **memory** is the RAM of the parts below together; hovering over it shows them, and
  they are updated every second:
  - Plexure itself (Rust): the native app, or for the web UI the server;
  - the Python sessions: the worker processes of all files with a session (and during a
    reload also the one replacing one), without processes the script starts; with
    several, each file's is listed;
  - Python VRAM, which is not part of the RAM total: only with an NVIDIA GPU whose
    `nvidia-smi` lists the worker;
  - in the web UI, the browser page. Browsers that can tell (Chromium, for a page from
    `localhost` or HTTPS) give the memory of the page, which can take a while to appear
    or update; elsewhere only its WebAssembly memory is shown, and labelled
    as such. The server marks its responses as cross-origin isolated for this;
  - in the web UI, for graphs with browser nodes, the Pyodide workers of the page
    (together) and, separately, the spare: the size of their WebAssembly memory (not counting their
    compiled code and JavaScript), as of the last time they finished something. They are
    "of which" parts of a measured browser page, and otherwise add to the total.

The toolbar starts with the symbol of Plexure (∑, also the icon of the web page), its name
and version. Hovering over the name shows what the word means ("Plexure: the act or process
of weaving together, or interweaving; that which is woven together."); hovering over the
version shows the commit it was built from. The title of the native window, and of the web page (shown on the browser tab), is
"Plexure - " followed by the name of the chosen file (without directories), or just
"Plexure" without one.

The toolbar has a "⟳ Reload" button, which loads the file again, and next to it a "⚙"
button, "Session settings", which opens (or closes) a small window with:
- "When the file changes" (there is no command line option for this):
  - "Do nothing" (at first);
  - "Highlight the Reload button": the "⟳ Reload" button is highlighted while the file
    differs from what was last loaded (also if loading that failed, until it changes
    again), and the user decides when to reload;
  - "Reload automatically" ("watching"): the file is reloaded whenever it changes, and
    the "⟳ Reload" button is disabled. A change while the file is still being imported
    ends that import and starts over, so that what is out of date is neither waited for
    nor computed. The import which replaced one is not ended in turn (it is followed by
    another), so that saving again and again cannot keep the file from being loaded.
  - "The file" is the script and the project's modules it imported: the `.py` files of
    modules in `sys.modules` below the script's directory, not in hidden directories,
    `site-packages` or `dist-packages`, not Plexure (the same rule as for the sources
    sent to Pyodide, `_worker._local_paths`). The worker lists them (absolute paths) in
    `Event::Loaded::sources` right after the import succeeded; modules imported later
    (inside a node function) are not watched. Deleting one counts as a change. After an
    import error the previous list stays (plus the script), so that fixing the module
    which broke the import is noticed.
- "Runs at once": how many node functions are computed at a time (1 to 64, at first 2), a
  number field; disabled when `--max-runs` fixed it, and it says how many runs wait for a
  place (see "How many at once, and in what order").
- In the web UI, "Browser nodes": off, one worker (at first) or two workers (see "Nodes
  in the browser").

Reloading keeps input values and node positions where name and type still match, and
recomputes everything (but for results in the database). A file that fails to import leaves the previous graph working.

In the web UI all browser tabs share one session: they see the same inputs and results
(but compute browser nodes each for themselves). The server tells each tab of changes as
they happen (server-sent events, `GET /events`), so a tab where nothing happens asks
nothing but the memory used (see also "Offline"). Each tab keeps a connection open for this, and over plain HTTP browsers open only
about six to one server: with that many tabs of it, they stop responding.
The web UI runs your code on request; it only listens on localhost unless `--host` says
otherwise, in which case anyone who can reach it can trigger computations and run any
Python file below the root (see "Changing the root").

The server sends the web UI itself gzipped (to browsers which take that), and a browser
which has it from an earlier visit only downloads it again if it changed.

A web page and the server it talks to must be built from the same commit. A page left open
while the server is replaced by another build reloads itself completely. If it still does
not match after that, it keeps working but shows an error, instead of reloading again.

### Offline
A web page which cannot reach its server, as while that restarts, shows a red "⚠ OFFLINE"
in the toolbar. It then only tries to connect again, less and less often (at most 4 seconds
apart), and asks nothing else.

What needs the server is disabled: the parameters and "Reset", "⟳ Reload", the choice for
browser nodes, computing, confirming and cancelling, selecting rows, editing and saving metadata,
choosing files and roots, ending sessions, and showing or clearing stored results.

What the page already has stays usable: the graph (panning, zooming, moving boxes,
selecting, highlighting), the layout of the tabs, the theme, the documentation, logs and
runs, and the rows, images and values which are shown (hiding columns, zooming images).
Fetching others, sorting a table, stepping through a batch or using an interactive plot
needs the server. Results computed in the browser can still be viewed that way, and browser
nodes computed again (as far as their inputs and Pyodide are already there).

Once the server answers again, everything shown is fetched anew.

## Keeping state
After a restart everything is as it was left, except that values are computed again.
Nothing has to be saved by hand.

Kept for Plexure as a whole:
- the folders picked from before, by kind of pick (root folders, paths, base directories of exports);
- the filters of the Logging view;
- the lock of the graph, "Highlight related" and its settings, "When the file changes", the choice for
  browser nodes, "Runs at once" (if one was chosen) and the theme, if one was chosen;
- the docking layout last used (without the tabs of data frames, images, plots and
  values), for files that have none of their own yet, and for the native UI the size,
  position (where the system lets programs place windows) and maximizing of its window.

Kept per root directory:
- the chosen file. It is loaded again if no file is given on the command line, and still
  exists. A file outside the root is not remembered.
- the file browser: whether it is open, on which side and how wide, whether it shows
  files or modules, and which directories are open.

Kept per file (by its full path), also while another file is shown:
- the values of the parameters are the session's (see "Scopes of the session"): they are
  in the database of results, matched by name and type as on reload, and not in the state
  of the UI;
- where the boxes of the graph are (placed by the layout or moved), the visible part of the graph
  and the selection;
- the docking layout: where the tabs and floating windows are, their sizes and which
  tab of each group is in front;
- which table, image, plot and value tabs are open, including those of what nodes displayed,
  and the scope it is pinned to (see "Values per tab");
- which scope Control shows (see "Scopes"; the scopes themselves are the session's);
- how each plot is shown, as chosen in the bar of its tab;
- what is viewed in them: sort order, hidden columns, widths, row numbers and first row of a table; index,
  zoom and position of an image; which values of a tree are open and how many are shown.

Not kept (but for results of `persist` nodes, see "Caching and persistence"): results (also not
the figures), text typed but not entered, other scroll
positions, the stacking order of floating windows and open menus or dropdowns.

Nodes with parameters (directly or upstream) only run once what the UI stored (the
selected rows) is there, so they never run with other values than before. Nodes without run on load. For `web`,
this means they wait until a browser has opened the page (or a parameter is set or a file
chosen through the server).

The native UI keeps this in an SQLite database, `$XDG_STATE_HOME/plexure/state.sqlite3`
(`$XDG_STATE_HOME` is `~/.local/state` by default). The web UI keeps it in the browser, in
an IndexedDB database called `plexure`, which belongs to the address (including the port)
the page was opened at: with another port or in another browser, nothing is restored.
Since all tabs share one session, a restarted server restores the values and file stored
by the first tab to reach it.

Both databases carry a schema version, which changes with most releases. A database of
another version, older or newer, is emptied; there is no migration. Only the settings
survive: "When the file changes", the choice for browser nodes, "Runs at once", the theme,
the lock of the graph, "Highlight related" and its settings, hiding the parameter nodes,
what the rows of the outputs have, hiding the pixel tooltip and the column types, and the
filters of the Logging view. Each is read by itself: one which this Plexure does not know
or cannot read is its default. Layouts, open tabs, places of boxes and folders and
everything else are discarded. A damaged SQLite file is replaced, settings included. If the database
cannot be used at all, Plexure works without keeping anything.

## Computation
Functions run in a long-running Python worker process, which is replaced on reload.

So that a reload does not wait for libraries to be imported again, a session keeps a
**spare worker** for the chosen file once it has loaded: a Python process which has
imported the installed modules the last load had imported (those in `site-packages`,
`dist-packages` or the standard library, in the order they were first imported), and
imports the file when it is told to. The next load takes it, and another one is started.
The project's own modules, editable installs and modules which use Plexure are never
imported ahead. It is only a head start: the spare replaces itself by a fresh process
before importing the file if a file of a module it imported has changed (an upgrade), if
an import statement of the project is gone (else the file could work only because of what
is left of it), or if the project now has a file with the name of such a module. A script
which sets something up *before* importing a library (an environment variable read at
import) is not detected: `--no-spare` of `plexure ui`, `web`, `serve` and `start` turns
the spare off. What libraries log or print while being imported ahead is not in the
Logging tab. The spare takes the memory of the libraries a second time.

Computation happens "live": a node runs as soon as everything in its parameter set has a
value (nodes without parameters run on load).

- An input is filled on Enter or when leaving the field.
- A parameter without a default is *unset* until a value is entered; once it has a value,
  nothing unsets it. A `str` can also be set to `""`.
- Invalid input (such as `abc` for a `float`) marks the row red and counts as no value.
- Inputs with a Python default value are prefilled with it. A shared parameter is
  prefilled if the defaults of the inputs bound to it agree. The `default` of a parameter
  goes first. Top-level scopes keep a copy (see "Scopes of the session").
- Explicit parameters may limit their values or offer choices (see "Limits, choices and
  defaults").

The user interface remains responsive during computation. While a computation is in
progress its previous output is cleared in the output table and a visual indication shows
it is underway. Tabs showing the result (data frames, images, plots and values) instead
keep showing the previous one, with a spinner on top, until the new one is there to be
drawn. Nothing more is fetched of the previous result meanwhile (rows or parts of a tree
not fetched yet show as "…"). The previous result goes away if the computation fails or
cannot run, such as when an input is invalid.
Independent nodes run in parallel threads, but only a few at once (see "How many at once,
and in what order"); browser nodes in the web UI one at a time. If
an input changes during a run, that run stays listed as *stale* until it finishes, its
result is discarded (but for being stored, see "Caching and persistence") and nothing
downstream of it is started. Only nodes which can be cancelled are told to stop then.

If a computation fails (an exception) the exception message is shown instead, in red,
with the details in a tooltip. Nodes downstream of a failed node do not run and show
which node failed.

If a computation succeeds but the result does not match the return type annotation, the
result is shown as normal with a warning symbol and an explaining tooltip. The value is
passed downstream unchanged. An `int` for a `float` is fine; a `bool` for an `int` or
`float` is not.

### How many at once, and in what order
At most a few runs of node functions are underway at once, **2** unless the session is
told otherwise: a heavy graph does not start dozens of threads which slow each other down,
and the user interface stays responsive. It is chosen
- with `--max-runs N` (1 to 64) of `plexure ui`, `web`, `serve` and `start`, which fixes it
  for the session, whatever a UI says;
- else in the session settings ("Runs at once", see "User interface"), for all UIs of the
  session, and it is kept with the UI's state (see "Keeping state") and applies when the UI
  restores, unless another UI or the command line chose before. A change applies at once
  to what starts next.

What counts is every run of a node function, foreground and background (jobs), including
a stale run until it ends (it still uses a core) and one which was told to stop until it
has. Loading a stored result, and what is asked of the worker for a page, an image or a
frame, are no runs of functions and are answered at once. The engine of a browser tab
(Pyodide has no threads) has a cap of one.

When more nodes are ready than there are places, those start first which contribute to
what the user looks at. A **tab in front** is a table, image, plot or value tab (also one
with values of its own or of a scope, and a plugin's tab of a node) which is the active tab
of its dock node, in the main window or in a floating window; not the rows of the output
table, the marks of the graph or the scope shown in Control, which are demanded but not
in front. With several UIs on one session, what is in front in any of them is. The order:
1. what a tab in front needs: the node of the tab, its overlays and what is upstream;
2. what other views have in view (tabs behind others, scopes, lazy nodes which were
   resumed);
3. the rest of what is computed for the user;
4. what only background contexts want (jobs), which also start nothing while a foreground
   context has a run underway.

Within each, upstream nodes come before downstream ones (by how many nodes are between a
node and the start of the graph), then those which have been ready the longest, then the
order of the graph. A run underway is never stopped to make room, and a change in what is
in front only changes the order of what waits. `plexure status` and `plexure runs` say how
many runs wait for a place, and the session settings do.

## Long-running computations
A node opts in to what follows by annotating an input with a type of Plexure's, which is
given an object or function made for each run. No `bind` is needed: nothing else could fill
such an input.
```python
from plexure import Run, node

@node()
def train(run: Run, epochs: int) -> float:
    for epoch in run.track(range(epochs)):
        ...
    return loss
```
The types are
- `Run`: both in one object, see "Run" below;
- `SetProgress`: a function `(n, total=None)` reporting progress;
- `ShouldStop`: a function returning whether the run is to stop.

Such inputs are no parameters and no data dependencies, whatever their names. Adding them does
not change which stored results a `persist` node finds. The graph view labels them
"progress", "cancel" and "run". An input annotated `Parameters` (a read-only `Mapping[str, object]`)
is given the values of the parameters the node's result depends on, see "Parameters of a node"
below. A node is cancellable if it has an input annotated `Run` or
`ShouldStop`. (`SetValue[T]` of `setter()` is bound explicitly, as it needs its parameter.)
A binding with `bind` of an input with these annotations takes precedence.

### Parameters of a node
An input annotated `plexure.Parameters` needs no `bind` and is no parameter or data dependency.
The engine gives the run, in `Arg::Parameters`, the values of the node's parameter set with the
branches in use (its own implicit parameters included) as the node would get them: keys are the
labels the inputs show (the parameter's name, `node.input` for an implicit one), values are
converted by the worker as for bound inputs (enum members, `Path`). Parameters not in use, and
optional ones left unused, are absent. For each input with `override(...)` the overridden
parameters are given too, with the values it sets. The mapping is read only. Since the parameter
set already decides the cache key, persisted columns, Recompute and invalidation, nothing changes
there; the binding itself is part of the persist fingerprint. It is not given in the browser.

### Run
`Run` has `progress(n, total=None)` (as `SetProgress`), `advance(k=1)` (adds to the amount
done, as `update` of `tqdm`), `total` (readable and settable, for when it becomes known),
`cancelled` (as `ShouldStop`), `check_cancel()` (raises `plexure.Cancelled` if the run is to
stop; the node ends, the run counts as cancelled and is not shown as failed) and
`track(iterable, total=None)`, which gives the items, as `tqdm` does:
```python
for item in run.track(items):  # progress per item, and a stop point before each
    ...
```
The total is `total` or else `len(iterable)`, if there is one. Before each item `track`
checks for cancel as `check_cancel()` does. A nested `track` simply reports in turn: the
latest report is shown. There is no function which finds the run by itself: a node can
only be cancelled if the graph says so, and that is by its inputs. `Run.null()` is a run
which reports nowhere and is never cancelled, to call a node yourself.

### Progress
`SetProgress` is a function `(n, total=None)`: `n` is the amount done so far
(not an increment) and `total` the amount there is to do, if known. Both are finite
numbers (`int`, `float`, or what converts to them); anything else raises in the node.

- It may be called from any thread of the node, and as often as is convenient: at most
  about ten reports a second reach the UI, the latest one among them (but for browser
  nodes, where what is left out is not made up for). Calls after the run are ignored.
- With a total, a progress bar shows `45% (450/1000) · 1 min 05 s left`; without one the
  text is `450 done`.
- The time left is estimated as `tqdm` does, from the rate since the first report, so a
  run which resumes halfway is not thought to be fast. An `n` lower than the one before
  starts the estimate anew.
- It is shown in the Runs view, in the node's row of the output table, and below the
  spinner of open tabs of the node.

### Cancellation
A `ShouldStop` input is a function without arguments which returns whether the run is
to stop; `Run.cancelled` and `Run.check_cancel()` are the same. Cancellation is cooperative: nothing interrupts a node which does not ask.

A run is told to stop
- when the user presses "Cancel" in the Runs view, or "⏹" in the node's row of the
  output table (in the column of buttons; for a lazy node whose tab button is there, at
  the end of the room for its value), and
- when it becomes stale: an input changed, or it is computed again.

**Whatever a node returns or raises after the function has returned `True` (or `check_cancel` raised) is
discarded**: it is not shown, passed on or stored. A run which finishes without having been
told keeps its result, even if "Cancel" was pressed. A run which had not started yet is not
started. Meanwhile the Runs view says "cancelling…".

A node the user cancelled is **cancelled**: its row says so, nodes downstream show
"upstream cancelled: <node>" and do not run, and it does not run again on its own. A "▶"
button in its row ("Run again") runs it, as do "Recompute" and a change of its inputs.

When a worker is to be ended while runs are underway which can be told to stop, they are
told and given time to, before the process is killed:
- for a **reload**, 1 second, before the new graph replaces the old one;
- for **shutting down** a session, and for ending Plexure (closing the window or Ctrl-C), 10
  seconds. The session is gone from the UI right away. A second Ctrl-C ends Plexure at once.

Without such runs there is no waiting. Browser nodes computed in the browser cannot be
told: the function always returns `False` there, and they have no "Cancel" button.
Progress works there.

### Confirmation
`@node(confirm=True)` has every call of the function wait for the user to confirm it.
```python
@node(confirm=True)
def submit(samples: int) -> str: ...
```
An action need not return anything: a `confirm=True` node may have no return annotation,
which means `None` (only such a node may leave it out). A node returning `None` has no tab;
once it ran its row says "done". A node bound to it is given `None`, which orders actions.
Recompute and a change of its inputs ask again. A `confirm=True` node returning `None`
cannot have `persist`.

Once all its inputs are there, the node is **blocked** instead of running. It, and what is
downstream of it, does not run: its row says "needs confirmation", those downstream
"waiting for confirmation of <node>". The Runs view lists it first, with a "Confirm"
button; its row in the output table has a "✔" button
doing the same. The Runs view lists every waiting call, of every scope and tab, with the
parameters it would run with.

A call can be asked for by an input which overrides parameters (see "Overrides"): then
the node's own result, for the user's values, may well be there while the node taking the
input waits. That call is confirmed on its own, apart from the user's: on the row of the
node taking the input, on the row of the node to be confirmed (beside its value), in the
Runs view, or with `plexure confirm NODE`, which confirms the node's own call first if
that waits too.

- Every call is confirmed on its own: after a change of an input, Recompute, a reload, or
  a change of the theme which would draw its figures again.
- A confirmation is for the inputs which were asked about: if they change before the
  click arrives (as from another browser tab), it does nothing and the node asks anew.
- A result found in memory or in the database is no call, and is used without asking.
- Open tabs of a blocked node, and of those downstream, keep the previous result, marked
  "outdated: waiting for confirmation". As while computing, nothing more is fetched of it.
- A browser node computed in the browser is confirmed in each tab.

### Lazy nodes
`@node(lazy=True)` has a node computed only once something needs its result:

- **it is in view**: a tab of its result, or of something inside it, is open, also when
  hidden behind another tab, floating, or restored at startup. In the web UI the tabs of
  every browser tab count, until that browser tab disconnects. The text in the output
  table does not count, nor does a table of stored results;
- **a node which is computed is bound to it**: that is, one which is not lazy or is itself
  needed, which has no result yet and has values for all parameters of its own inputs. So
  a lazy node upstream of one which is not lazy is computed like any other. Browser nodes
  which are not lazy count too. A `query` needs nothing;
- **"▶" ("Compute")** in its row was pressed, shown for a node whose results have no tab
  (such as `float` and `str`). That is for once: after a change of inputs it waits again.
  Recompute of a computed node computes it again.

A lazy node which is not needed says "not computed", as do lazy nodes bound to it. Closing
a tab does not stop a run underway, whose result stays until the inputs change. A result
found in memory or in the database is shown whether or not the node is needed.

For a node whose result is not there, the row has the button of its tab, chosen by the
return annotation: 📋 for Polars data frames, 📈 for matplotlib figures, plotnine plots and
ImGui views,
🖼 for PIL images and `@image` nodes, 🔍 for dicts, lists, tuples,
pydantic models and dataclasses. Else
(also for `object`) it is "▶". Once computed, the button is that of what was returned.

A node returning a `Parameter` cannot be lazy: importing the file fails. A lazy node with
`confirm=True` asks only once it is needed.

A node which only branches of conditional bindings take is on demand in the same way, see
"Conditional bindings".

## Disabled nodes
A node can be **disabled**: it is not computed, and neither is what takes something from
it. Nodes are enabled unless said otherwise.

- **By hand**: "🚫 Disable" and "Enable" in the menu of its box in the graph and of its row
  in the outputs, `UiAction::SetDisabled` behind both, and `plexure disable NODE` and
  `enable NODE`. It holds for the file, in every scope and job, not per scope. It is kept
  by node name in the database of results, across reloads and restarts; a name the file
  does not have for a while is kept.
- **In the code**: `@node(disable=True)`. It cannot be enabled in the UI or on the command
  line, whose entry is shown but disabled.
- **What it spreads to**: what takes its result, directly or further down: data inputs
  (also ones with overrides), the node deciding a conditional binding, and what takes a
  parameter it defines. Only the branch of a conditional binding in use counts. What is
  merely ordered after it is not disabled: the node an overlay is drawn on, one which edits
  or queries a table of metadata, and a history query, which reads what the database has.
- **Computing**: a disabled node has no result and no error. What there was of it is let
  go, runs underway are stale (and asked to stop, if they can be), and stored results are
  not loaded. Kept results (`cache`, `persist`) stay, and are used once it is enabled.
  A lazy node or a `confirm` one does not ask while disabled.
- **Parameters** are not disabled by hand. One which only disabled nodes take is grayed,
  in the graph and in Parameters; it can still be edited.
- **An input not connected** (`plexure.Input()`, see "Libraries of nodes") disables its node,
  which says "not connected"; what takes from it says "upstream not connected: NODE".
- **A parameter without a value** disables what needs it in the same way: those nodes and
  what takes from them are faded until it has one. They say "waiting for input".
- **Shown**: the box in the graph is faded and marked 🚫 (its hover says why), the name and
  value of its row in the outputs are faded, and the row says "disabled", "disabled in the
  code" or "upstream disabled: NODE". Its tabs and previews stay, faded, with what they
  showed, marked "disabled"; nothing more is asked of the old result.
- **Jobs**: a combination whose targets need a disabled node does not run, and fails saying
  which node is disabled. Automatic jobs which need a node start over when it is disabled
  or enabled.

## Debug display
`plexure.display(value, label=None)` shows a value from inside the body of a node function.
`value` can be anything which is shown as the result of a node: values of the types of
"Supported data types", data frames, arrays, images, plots, and structures of those. It
returns `value`. A `label` that is not a string is a `TypeError`. Whatever the function calls
of it, `display` does nothing but return the value, unless debug display is on for the node
and the call is made on the thread which runs the node (not on others the node starts, nor
outside Plexure). Nothing is kept for runs of nodes which are not shown by the session
(`plexure.show()` imports and does not run them).

### Turning it on
"Debug display" in the menu of a node (a checkbox-like entry, pressed while it is on) turns
it on or off for that node, in the scope shown in Control. It then holds in that scope and in
every scope and tab below it, like a value inherited down the tree (see "Scopes"): the node
is computed with a place for what it displays wherever it is, and in a scope which is not
below, such as `Default` when it was turned on in `Default/tuning`, it is not debugged and
keeps using its cache. A node is debugged by name, also one which displays nothing itself
(what it takes its inputs from may). Where a scope above has it on, the entry is pressed and
disabled, and says on hover where ("on in Default/tuning"): it is turned off where it was
turned on. Tabs have no entry of their own: a tab shows what a node computed with the values
of its context, and the run is a debug run when the node is debugged in the scope the tab
is below. It is kept with the scope, by the name of the node, in the database of the file
(see "Scopes of the session"), so it comes back with a restart, in every UI. Turning it on
computes the node again in those contexts, with what depends on it, as its result lacks what
it displays; turning it off drops what was displayed there (not in contexts which still have
it on) and computes nothing. The combinations of jobs and the hidden contexts of overrides
never keep displays, even below a scope which does: jobs keep storing their results, and
nothing is kept which no one shows. Contexts which agree on the values of a node, and on
which of it and of what it takes its results from are debugged, share one run, as they
share any. While it is on:
- the results of the node are not taken from the memory cache or the database, and not put
  there: the function is called for every change of the inputs. The menu of the node warns
  of this if it has `cache` or `persist`;
- the node is called with a place for what it displays. A node which a browser computes is
  called by that browser, and a browser which does not compute it has nothing to show.

### What is kept
Per run, at most 25 things: the values by their label. A value shown under a label which was
used replaces the value of that label, keeping its place; calls without a label are named
"display 1", "display 2" and so on in the order of the calls. A value with a new label after
there are 25 is not kept; the last row under the node in Nodes says how many were not ("(+3 not
kept)"). A value is described when `display` is called, as a result is when the node is
done: later changes to it do not show. A value which cannot be shown is shown as an error
in its place, and does not fail the node. A figure is drawn then, in the colors of the run,
and is no interactive plot; changing the theme computes such nodes again.

An array is shown as an image if the node has `@image` and the array has as many axes as its
`dims`; otherwise as a table if it has one or two axes and else as text. For another image
pass a `plexure.Image` or a PIL image. A `plexure.Image` of an array needs the `@image` of
the node as everywhere.

What is displayed is neither stored nor cached. It is there until the node runs again, as
the worker which keeps it is the one which ran the node: after a reload it is gone, and so
is it for runs of nodes which were loaded from the database or cache (which is not the case
while debug display is on).

### Showing it
The values of a run are the children of one structured value (see "Structured values"),
named by their labels, which the 🐞 button under the node in Nodes shows in a tab titled
"🐞 <node> displays", a tab like others: following the scope shown or pinned to one, and showing
what the node displayed with the values of its context. Data frames, images and plots in it
have buttons which open tabs, as those in results do (and as the rows under the node do).
The tab shows nothing else of the node.

The tab is updated while the node runs: a report is sent when something is displayed, at
most four times a second, and once more when the run ends, whether it succeeded, failed or
was cancelled. Until the next run displays something the tab keeps what an earlier run
did; if a run ends without displaying anything, that is gone. Open tabs fetch what they show
again with each report, which is a new run id (the worker is told which of its trees that
stands for, `Alias`) and keeps the old tree on screen until all that is open of the new one is
there. Runs which are stale when they report are dropped.

Tabs which are open stay open, and are kept per file, when debug display is turned off or the
file is reloaded: they say that debug display is off for the node there or that the node has
not displayed anything.

## Caching and persistence

A node's result is kept until something it depends on changes: a parameter, the theme for
figures, or a reload. Then it is computed again. This cannot be turned off. On top of it,
nodes can opt in to keeping **more results**: in memory (`cache`), or in a database that
survives reloads and restarts (`persist`).
```python
@node(cache=True)
def a(x: int) -> pl.DataFrame: ...             # every result, in memory

@node(cache=True, cache_size=10)
def b(x: int) -> pl.DataFrame: ...             # the 10 last used, in memory

@node(persist=True, version="1")
def c(x: int) -> float: ...                    # every result, in the database

@node(cache=True, persist=True, version="1")
def d(x: int) -> float: ...                    # both

@node(persist=True, version="1")
def e(x: int) -> pl.DataFrame: ...             # in a file, see "Files"
```
All are keyword arguments of `node`:

| Argument | Type | Default | Meaning |
|---|---|---|---|
| `cache` | `bool` | `False` | keep results in memory |
| `cache_size` | `int` or `None` | `None` | at most this many results; `None` is no limit |
| `persist` | `bool`, `"file"`, `"inline"` or `"compress"` | `False` | keep results in the database, see "Files" |
| `version` | `str` or `None` | `None` | the version of the node, chosen by hand |

Below, `persist` nodes are those with `persist` other than `False`. These fail the import of the
file: an argument of another type or another string for `persist`, an empty `version`,
`cache_size` below 1 or without `cache=True`, a `persist` node without `version` or with
`browser=True`, a value of `persist` which does not fit the type (see "Files"), and a wrong
`query` (see "Queries").
`version` can be given without `persist`.

### Results that are kept
A result is stored by the values of all parameters upstream of the node (its own among
them), as values: `1` and `1.0` are the same `float`. Where the node or one upstream of it
queries the database, it is also stored by what the query gives (see "Queries"). When those have values and a result
is stored for them, it is used instead of calling the function:
- it is looked up in memory first, then in the database; what the database had is then also
  kept in memory, if the node has `cache=True`;
- it is shown **without waiting for the nodes upstream**, even if one of them is still
  running or has failed;
- nothing the function did besides returning happens again, such as logging.

Storing results does **not** make computation lazy (see "Lazy nodes" for that): every
node which is not lazy is still computed, whether
or not what is downstream of it has a stored result. To save an expensive node from
running, give that node `cache` or `persist` itself.

- A stored result may not belong to what is shown upstream, if a function upstream does not
  return the same for the same parameters (such as one reading a file or using random
  numbers).
- The result of a stale run (see "Computation") is stored, for the values it ran with.
- Failures are not stored.

### Code versions
Every node has a **code version**, a digest the worker computes from the code it runs
(`python/plexure/_version.py`):
- the node's function with its decorators;
- what it refers to in the script (functions, classes, constants), and the top-level
  statements which make or may change them, such as a call on a registry or a decorator
  of the script's own which registers functions;
- the whole file of each of the project's modules it reaches (and editable installs), and
  what those import in turn;
- the versions of the installed packages it reaches, and that of Python.

Comments, docstrings and formatting are not part of it. A node it is bound to is not
part of it either (the graph has that). Where what code refers to cannot be told
(`globals()`, `eval` and the like, a function without source), it covers the whole script.
A value made at the top of the file is versioned by the statements which make it, not by
what it is.

### What results depend on
A node is taken to return the same for the same inputs. What it takes from outside is
part of what its result is kept by:
- **Files.** Of every parameter upstream of type `pathlib.Path` whose value names a file,
  the modification time and size of the file are part of the key of the result (not of
  `confirm` nodes, which do not act again because a file changed). The session looks at
  these files twice a second, and before it takes the result of a run: a changed file
  computes what takes it again, in every context. Relative paths are relative to the
  directory Plexure runs in. A directory, a `str` and anything remote are not seen.
- **Files a node reads by itself**, which it names with `plexure.track_file(path)` in its
  body, just before reading them; it returns the path. They are known only once the node
  has run, so they are no part of the key: a result has the modification time and size
  each file had at the call, and those of the results it was computed from, and is used
  (from memory, from a table of `version="auto"`) only while all are the same. The session
  looks at them as at the others, and a change computes the node and what is downstream of
  it again, also if the run failed. A file which is not there may be named: the node runs
  again when it is. Of a directory, only that entries are added, removed or replaced is
  seen. A `confirm` node does not act again for them, and what it returns has none. Only
  the thread which calls the function is listened to. In a browser the call does nothing.
- **`plexure.track_file(path, watch=False)`** names a file whose changes compute nothing
  by themselves, such as a log which is written to all the time, or one read by a node
  which takes long. What is kept is used only while the file is the same, as above. A
  result which is shown stays when the file changes, and is marked as outdated, as is
  everything computed from it: "Recompute" of the node is highlighted in the outputs and
  tabs, its menu and `plexure show` have a warning naming the files. Recompute of an
  outdated result also computes what is outdated upstream of it. A change during the run
  does not repeat it. A file which a node, or one upstream, also names without
  `watch=False` is watched for that node. Files of parameters are always watched.
- **A file which keeps changing** while what reads it is computed (a node writing the
  file it takes or names) computes it again twice, then no more; the node has a warning.
- **`@node(pure=False)`** says the result does not follow from what the node takes:
  nothing of it, or of what takes from it, is kept over a reload (unless it, or a node
  between them, is tracked by value). It cannot be combined with `persist`.
- **`@node(tracked_by="value")`** says that what is downstream depends on what the node
  returns, not on what that is computed from; see "Nodes tracked by value".
- A `version` given by hand says when stored results (`persist`) change: the files do not
  make a stored row outdated then.
- Automatic jobs do not start over when a file changes.

### Nodes tracked by value
Results downstream of a node are found by what the node is computed from: it is *tracked by
inputs* (`tracked_by="inputs"`, the default). `@node(tracked_by="value")` has them found by
what it returns: it is *tracked by value*. That helps where a node often returns the same
for something else, such as one which loads a file, asks a server or rounds.

- In what results downstream are kept by, a digest of the node's result takes the place of
  the parameters, files, history, records and code versions upstream of the node. A
  parameter which also gets there another way still counts. So does what an input overrides
  (`override`): the same node taken with other values is another digest.
- It is said of one node and not inherited. With `load` (by value) → `clean` → `plot`,
  results of `clean` and of `plot` are both found by the digest of `load`; a `clean` which
  returns the same for another `load` still computes `plot` again.
- Only nodes downstream with `cache` or `persist` have results to be found; the others run
  again as before, whatever the value.
- Until the node has a result, what is downstream waits for it, also what may be stored:
  the node runs first, or is itself found. While it fails, nothing downstream is shown.
- **Recompute** of the node runs it, and what is downstream looks for its results by the
  new value. "Clear" drops all that is kept downstream, as of any node.
- It goes with `pure=False`: the node runs on every load, and what is downstream may be kept
  over a reload, or stored, which it may not be otherwise. Files the node reads
  (`track_file`) compute the node again when they change, and what follows only for another
  value.
- **Types.** Everything `persist` can store, enums and `Literal`s: the return annotation has
  to say one of them, else declaring the node fails. A node returning a `Parameter` cannot
  be tracked by value; what takes the parameter goes by its value already.
- **The digest** is made by the worker right after a run, and when a result is read from the
  database. It is of the exact contents: the type, all numbers to the last bit, the names
  and types of columns, the order of rows and of the keys of a dict. How arrays and
  Polars data frames are laid out in memory does not count.
- A result which has no digest, as it is not of the annotated type or holds something which
  cannot be stored, counts as a new value every time: the node has a warning saying why,
  and what is computed from it is not stored in the database.
- Selecting a stored row downstream cannot restore the parameters upstream of the node,
  which are no columns: several values of them may lead to the same result.

### Memory cache
Any result can be cached, of any type, also one that does not match the annotation.

- With `cache_size` the least recently used result is dropped to make room.
- Results with figures are also stored by the theme they are drawn in (see "Plots").
- The cache is emptied by shutting down the session and when the worker exits. A file
  that fails to import keeps the previous graph and its cache. Sessions of files which are
  not shown keep theirs.
- A successful reload keeps the results which still hold, and drops the others. A result
  holds if its node is still `cache=True`; the node and everything upstream of it (up to
  nodes tracked by value, whose digests have to be the same instead) have the
  same code version (or the same `version` given by hand) and return annotation and are
  wired the same; the choices of its parameters are the same; none of them is
  `pure=False` or `confirm=True`; and neither the node nor its new version has a named
  worker. It is found again, as before, by the values of the parameters and by the digests
  of files, history and records.
- The object is copied from the old worker to the new one, encoded as between named
  workers, so only the types that allows are kept, and shared objects become copies. What
  cannot be encoded or decoded is computed again. The reload waits at most 5 seconds for
  the old worker to hand results over.
- Browser nodes computed in the browser have a cache in each tab, emptied together with the
  tab's Python.
- The objects themselves are kept, not copies. A node that changes an input in place
  changes the cached result, and an object that can only be used once (such as a generator)
  stays used up.
- There is no limit to the memory used other than `cache_size`; the toolbar shows what is
  used (see "Framerate and memory").

### Database
`persist` keeps results in an SQLite database. It is read and written by Plexure itself, not
by the Python worker. Results which are not primitive are mostly kept in files beside it
(see "Files").

**Which file.** The first of:
1. `--database FILE` of `plexure ui` and `plexure web`;
2. the environment variable `PLEXURE_DATABASE`;
3. for a script in a git repository with an `origin` remote: a file below
   `$XDG_DATA_HOME/plexure/db/` (`$XDG_DATA_HOME` is `~/.local/share` by default), named
   after the origin URL and the script's path in the repository. The URL is normalized, so
   that the ways of writing it for the same repository (HTTPS or SSH) agree, and
   credentials and ports in it are left out;
4. else a file there named after the full path of the script.

So clones of a repository **share** a database, whatever branch they are on. Without an
explicit file, each script has its own; an explicit one is shared by all scripts shown.
Missing directories and files are created, only for files with `persist` nodes. Their path
is shown in Control.

**Versions.** `version` is for the user to change whenever the node would return something
else for the same parameters: because its code changed, or a helper function, a library or
a data file it uses. Plexure does not detect that. Each version has its own table, so
going back to a version finds its results again. The versions of the versioned nodes
upstream are part of what a result is stored by.

Nodes upstream need no version. Changes to the code of an **unversioned** one are not
noticed, and stored results downstream of it are then outdated. The information of a `persist`
node (in its menu in the output table) lists the unversioned nodes upstream
of it, and the path of the database file.

**Tables.** There is one per script, node and version, named
`<script>@<node>@<version>`, where `<script>` is the path of the script in its git
repository, or else its full path. It has:
- `version="auto"` is the version of the code: a digest of the code versions (see "Code
  versions") of the node and of everything upstream (a `version` given by hand where a
  node upstream has one), their return annotations, the wiring and the choices of the
  parameters. It is used only when asked for. All such versions share a table, in which
  the version is a column, and so is the digest of each file a parameter upstream names (the files of `plexure.track_file` are in the column `files`, by which rows are not found);
  a change of the parameters upstream makes another table. A node with `pure=False`
  upstream, or itself, keeps nothing and says so. In the Database panel ("Outdated") and
  with `plexure database prune TABLE` the rows of other versions, and their files, are
  deleted.
- a column `p:<name>` per parameter upstream that can be given a value, with the name as in
  the user interface. Where inputs are bound conditionally (see "Conditional bindings"),
  upstream is that of every branch, and a column which only some branches have may be empty
  (NULL, no `NOT NULL`): where the result was computed with another branch. Such rows are found
  with `IS`, not `=`. The same goes for `q:`, `a:` and `n:` columns, and for the column of a
  parameter whose node may return `None` (see "Parameters defined by nodes"): empty where
  it was not used. Whether it may is part of the fingerprint;
- a column `v:<node>` per versioned node upstream;
- a column `q:<node>` per node queried by it or upstream of it, with a digest of the data;
- a column `n:<node>` per node upstream which is tracked by value (see "Nodes tracked by
  value"), with the digest of its result, instead of the columns for what is only upstream
  of that node (`n:<node>:<hash>` for one taken through `override`);
- a column `result`;
- for results which are not primitive, a column `format` which says what is in `result`:
  `file` (the path relative to the data storage), `npy` (the bytes of an array, a blob) or
  `json` (the JSON text).

Columns for `int` and `bool` are `INTEGER`, for `float` `REAL`, and for `str`, choices (by
their names) and versions `TEXT`. SQLite ignores the case of names, so in table and column
names uppercase ASCII letters are written as `%` and their hexadecimal code, as are `%`
and `@` within a part.

The values of `keep_recent` parameters (see "Recent values") are in a table of their own,
`plexure_recent`, made when first needed; it does not change the format of the database. Likewise
the jobs of a script (see "Jobs") are in `plexure_jobs` (script, id, the job as JSON), and the nodes disabled by hand (see
"Disabled nodes") in `plexure_disabled` (script, node).

"Upstream" does not go through a query: the parameters, versions and nodes above a queried
node are not upstream of the nodes querying it.

**Fingerprint.** Stored with each table is a fingerprint of the node and everything
upstream of it: the names of the nodes and of their inputs, what each input is bound to
(of a query only the name of the queried node; of a conditional binding the condition, whether
the input does without, and each branch with the value which chooses it and what it is, but
not which one is in use),
the text of transforms (see "Transforms": so changing one is another fingerprint, which
"Clear" or another `version` resolves), what inputs override with which values (see
"Overrides"), and the Python defaults of the inputs whose
parameter cannot be given a value. It does not
include code, docstrings, annotations or versions. Of constants of conditional bindings only
their labels count: change the `version` when a constant changes.

**When persistence is disabled.** For a `persist` node in these cases, with a warning in its row
of the output table (see "Output table") that stays and says why. The node is computed (and cached, with
`cache=True`) as usual:
- the return annotation is none of those under "Files" and not `float`, `int`, `bool` or
  `str`;
- an explicit parameter upstream has no name, or another one upstream has the same name;
- a default that belongs in the fingerprint is not `None`, a `bool`, `int`, `float`,
  `str`, `bytes`, an enum member or a tuple of these (others may look different every time);
- the table exists with other columns or another fingerprint ("its table in the database
  has other columns", "what is upstream of it changed … (another fingerprint)"). This is
  fixed by changing the node's `version`, or by clearing its stored results (see "Origin,
  recomputing and clearing"), which deletes the table of that version with its rows and
  files and makes it again for the graph as it is. The warning says how many rows that
  deletes, and `plexure status` says "table out of date (N rows): clear or change the
  version";
- the database cannot be opened, was written by a Plexure with another format or is some
  other database. It is left as it is;
- results go into files, but no data storage is given and there is no home directory.

All but the failure to open the database are checked when the file is loaded.

**Results that are not stored**, with a warning in the output table, while persistence
stays on for others:
- the result does not match the annotation;
- an `int` parameter or result does not fit in 64 bits (signed);
- a `float` parameter or result is NaN;
- it cannot be written (see "Files"), such as for a library which is not installed or a
  full disk;
- reading or writing the database failed.

A primitive result from the database has exactly the annotated type, such as a `float`
where the function returned an `int`.

Running several Plexure processes on one database at once, such as `ui` and `web`, is not
supported: it is not prevented, and what fails because of it is warned about.

### Files
Beyond `float`, `int`, `bool` and `str`, a `persist` node can be annotated to return what is
below. Results come back with the same type and value, or are not stored. Nothing is
pickled.

| Return annotation | Stored as | Not stored |
|---|---|---|
| `polars.DataFrame` | Parquet, compressed as Polars does by default (zstd) | what Parquet cannot hold, such as `Object` columns |
| `pandas.DataFrame`, `pyarrow.Table` (and Modin, cuDF) | Parquet, written and read by their own library | what its Parquet writer refuses, such as mixed `object` columns or duplicate column names; a frame inside a structured value |
| `numpy.ndarray`, `numpy.typing.NDArray[...]` | NPY or NPZ; with `@image` a TIFF | object arrays, subclasses such as masked arrays |
| `PIL.Image.Image` | TIFF | modes other than `1`, `L`, `LA`, `P`, `PA`, `RGB`, `RGBA`, `CMYK`, `LAB`, `I`, `F` and `I;16`; several frames |
| dicts, lists, tuples (and subclasses), pydantic models | JSON | see below |

The values of `persist`:

| Value | Meaning | Allowed for |
|---|---|---|
| `True` | primitive results in the database, others as `"file"` | all |
| `"file"` | an uncompressed file | all but primitive results |
| `"inline"` | in the database itself | primitive results, arrays without `@image`, structured values |
| `"compress"` | a compressed file: NPZ instead of NPY, deflate in TIFF | arrays, images, structured values |

- For structured values `"compress"` compresses the arrays and images inside, not the
  JSON. There is no compressed form in the database.
- A value of more than 64 MiB which `"inline"` would put into the database goes into an
  uncompressed file instead.
- With `@image`, only an array which matches `dims` (with a data type images can have, and
  not empty) is a TIFF; others are NPY or NPZ. The TIFF has the axes as (batch,) height,
  width, channels, with a page per image; loading restores the array's own order, shape
  and data type. Writing and reading it needs `tifffile` (`plexure[image]`).
- Of a PIL image the mode, size, pixels, palette and transparency are kept, not EXIF or
  other `info`. It comes back as a plain `PIL.Image.Image`.

**Structured values.** What JSON can say is plain JSON; anything else is an object with a
key `$plexure`: tuples, named tuples, enum members, `bytes`, floats which are not finite,
`int`s beyond 64 bits, numpy scalars, pydantic models and dicts with keys which are not
strings (or `$plexure`).
- Arrays, data frames and PIL images inside are files of their own, referred to by name,
  also with `"inline"`. With `@image`, it applies to the arrays inside.
- Classes are referred to by module and name. Loading only looks in modules which have
  been imported, and only builds enums, named tuples and pydantic models.
- A pydantic model is built without validating it again. If its fields changed, the
  stored result is not used. Computed fields are not stored.
- A value used twice comes back as two equal copies.
- It is stored whole or not at all. Not stored are values of other types (such as sets,
  dataclasses, `OrderedDict` and figures), values containing themselves or nested over
  100 levels deep (less for deeply nested tuples and tagged values), strings with lone
  surrogates, pydantic models with private attributes and classes which cannot be found
  by their module and name (such as those defined in functions).

**Data storage.** The directory of the files is the first of:
1. `--data-storage DIRECTORY` of `plexure ui` and `plexure web`;
2. the environment variable `PLEXURE_DATA_STORAGE`;
3. a directory below `$XDG_DATA_HOME/plexure/data/` named like the database file in
   `plexure/db/`; with an explicit database, named after the full path of that file in
   the same way.

So every database has a directory of its own (moving an explicit database means giving
the old directory with `--data-storage`); one given by the user can serve many. It has a
folder per node and version, in which every result is a file with a random name, or a
folder with several. Paths in the database are relative to it. A path which is not that
of a result of the row's node and version is neither read nor removed. The information of
such a node shows the directory.

**Writing and loading.** The Python worker writes a result (under a temporary name, then
renamed) before reporting the run done; Plexure then writes the row, and removes the files
of the row it replaced. The files of a result which is not stored after all are removed.
Loading reads the whole value, without holding the worker up. If that fails (a file which
is gone or damaged, a class which changed, not the annotated type), the node is not
failed: it gets a warning, waits for its inputs, computes and replaces the row.

Files of older versions stay, as their tables do, as do files left by a crash or a killed
worker. There is no limit to their size.

### Stored results as a table
For every `persist` node returning `float`, `int`, `bool` or `str`, its menu in the output table
has an entry (💾 "Show stored results") which opens a tab with the results the database has of it, whether or not
anything is computed. Arrays and structured values are not offered, also with `"inline"`.
The tab is called `<node> (stored)` and works like one of a data frame (see "Data
frames"). It does not need Polars, and the file needs nothing but `persist`.

- **Rows** are those of the table of the node's *current* version, with whatever versions
  upstream they were computed with. Other versions of the node are not included. Clones
  sharing the database show up.
- **Columns**: the parameters upstream, then the versions of the versioned nodes upstream,
  then `result`. The node's own inputs are named as in the function (`a`), other
  parameters as in the user interface (`Scale`, `load.x`), versions `<node>.version`. A name
  which is taken gets a number: `result_2`.
- **Types**: `Float64`, `Int64`, `Boolean` and `String`; choices are their names.
- Rows are sorted by the parameter columns, unless sorted by a column.
- The rows follow what Plexure writes and clears. What others write shows after 🔄 of the
  node or a reload.

Without the entry, persistence is disabled for the node (see above) or its type cannot be
shown. Clicking a row restores its parameter values (see "Selecting from results").

### Queries
`query(target, what=None, *, all=False)` is the one way to bind an input to what the database
has. `target` is:
- a node: `query(node)` or `query(node, "history")`, all results of a `persist` node
  returning `float`, `int`, `bool` or `str`;
- a class decorated with `@metadata`: what the user entered, see "Metadata". It has nothing
  else to say, and `all=True` is for it.

`all=True` with a node, any other string than `"history"` and any other `target` fail the
import.

#### History
An input can be bound to all results the database has of a node:
```python
from plexure import node, bind, query

@node(persist=True, version="1")
def experiment(a: int, b: int) -> float: ...

@node()
@bind(experiments=query(experiment))
def summary(experiments: pl.DataFrame) -> str: ...
```
The input gets the data frame of "Stored results as a table": the same rows, columns,
types and order, with the choices as strings. It is empty, with the same columns and
types, while nothing is stored. Results which are never stored (see "Results that are not
stored") are not in it. Polars is needed; the annotation of the input is not checked.

These fail the import of the file: `query` of something else than a node, the history of a
node without `persist` or one not returning `float`, `int`, `bool` or `str`, and a browser
node using `query`.

**A query is no data dependency.**
- The node does not wait for the queried one. It runs with what is stored, also while the
  queried node is running, has failed or lacks a value.
- The parameters of the queried node and those upstream of it are not parameters of the
  node querying it, which has no "upstream" through a query: neither for highlighting nor
  for 🔄 and 🗑, which do not pass from a queried node to those querying it.
- A node can bind both a node and a query of it. The former is a dependency as usual.

**It runs again when the data changes**: when Plexure writes a row with a new value or
clears the table. So do the nodes downstream of it. A result loaded from the database, or
one equal to what was stored, changes nothing. What other programs write is seen after
🔄 of a node using the query, or a reload.

**Keeping results.** Nodes with a query and those downstream of them can have `cache` and
`persist`. Results are kept by the parameters upstream and a digest of the queried data, so a
kept one is only used when the data is as it was. The version of the queried node does not
count, only what it stored. `persist` keeps a row (and file) per state of the data until 🗑;
there is no limit but `cache_size` in memory. If such a node is itself queried, its frame
does not have the digest, so rows can agree in all but the result, with nothing to tell
them apart.

A node querying one whose persistence is disabled fails, saying why; so does one which
cannot be read. All rows are read after each change and given to the node whole, which is
meant for thousands of rows rather than millions.

The graph view draws the edge of a query dashed, and says `history` or the name of the
table at the input. It starts at the node's row of stored results (see "Stored results and
tables of metadata in the graph view"), not at its result port.

### Origin, recomputing and clearing
In the output table, the menu of a node with `cache` or `persist` says whether the shown
result was **computed**, or came from the **cache** or the **database**. The menus have
entries for:

- **Recompute** (🔄, every node): computes the node and everything downstream of it again for
  the current values, without looking at stored results, and replaces those.
- **Clear** (🗑, nodes with `cache` or `persist`, or with such nodes downstream): after a
  confirmation, removes all stored results of the node and everything downstream of it:
  all of the memory cache, and all rows of the tables of their current versions with
  their files. What is shown stays. Tables of nodes whose persistence is disabled are left
  alone, but for those whose table no longer fits (other columns or another fingerprint,
  see "When persistence is disabled"): that table is dropped with its rows and the files
  they name (only those which can be results of that table), and made again for the graph
  as it is. The confirmation says how many rows go. Such a node keeps its results from
  then on, and is computed again so that its current result is kept too. Tables of
  metadata are never dropped this way. Since clones share the database, this affects them
  too.

### Database explorer
The **Database** panel (🗄, from the "View" menu, a tab of the bottom area beside Runs) and `plexure
database` list every table of the database of results of the file shown (see "Which
file"), also when the file has no `persist` node: the path and size of the database file,
the data storage, and per table its name, node (or model) and version, number of rows,
the size of the files of its results in the data storage, and its use. Tables are grouped
by kind, which is told by their names and Plexure's bookkeeping tables, not by their
columns:
- **Results**: tables of `persist` nodes (those with a fingerprint), of the file shown or
  not. Their use is **in use** (the table of the current version of a node of the file),
  **other version** (of a node of the file, at another version), **not used** (of the
  file, of a node it no longer has or which no longer has `persist`) or **other script**
  (of another script sharing the database);
- **Metadata** and **Drafts**: the tables of records of metadata and of what was not
  saved (see "Metadata");
- **Archived metadata**: what `archive` put aside, `<table>@archived@<time>` and
  `<table>@archived@draft@<time>`;
- **Recent values** (`plexure_recent`), **Bookkeeping** (`plexure_tables`,
  `plexure_metadata`, `plexure_metadata_format`, `plexure_jobs`, `plexure_notes`,
  `plexure_disabled`, SQLite's own) and **Other tables**,
  which something else made; these are left alone.

The panel reads the database when it is shown, after a reload and after a change (🔄 reads
it again), not periodically. What can be done, each after a confirmation:
- **Delete** a table of results which is not in use: the table, its fingerprint and the
  files its rows name, as far as they can be results of that table (in its folder of the
  data storage; others are left), then the folder if it is empty. The confirmation says
  how many rows and how much of files go. The table of a node of the file is not deleted
  but cleared through the node (see "Origin, recomputing and clearing").
- **Archive** a table of metadata (also of another script) with its drafts, and
  **Migrate** one of the file shown, as `plexure metadata archive|migrate` do. Records
  users entered are never deleted otherwise: a table of metadata or drafts cannot be
  deleted, an archived copy only from the explorer, whose confirmation says it holds
  records users entered.
- Nothing is changed in a table which another file the session keeps uses ("shut it down
  first").

In the web UI only clients who may change the root (see "Changing the root") may change
the database, as it holds the tables of other scripts; others see the list, with the
buttons disabled, and the server refuses their changes. `VACUUM` is not run: the file
keeps its size until SQLite reuses the space.

## Contexts
The values of Parameters are those of the **main scope**, `Default` (see "Scopes
of the session"): the engine's own root context has none and computes nothing. A session can
also compute nodes under other values at the same time, without changing what the inputs
panel shows: in **contexts** below a scope. `plexure show NODE --with NAME=VALUE`
makes one (see "Command line"), jobs make one per combination (see "Jobs"), and
frontends can through the actions below: the UI for its tabs, which are leaves below a
scope (see "Scopes" and "Values per tab").

| Context | Made by | Below | Seen in snapshots |
| --- | --- | --- | --- |
| Scope of the session | the session, one per scope | the scope above it, else the engine's root | everyone's (`scopes`) |
| Tab | the UI, while the tab is open (it sets nothing) | the selected scope, or the one it is pinned to | of that UI |
| `show --with`, `--scope` | the command line, for one command | the scope named, else the main scope | no |
| Job combination | the session, until its targets settled | the scope of the job | no (the job's status is) |
| Hidden, for overrides | the engine, while a node needs it | the context of the node taking the input | no |

They nest as the table says: an override in a node shown in a tab of a scope is computed
with the scope's values, the tab's and the overridden ones. Whatever made them, contexts
agreeing on the values a node depends on share its result (see "Shared results").

Contexts form a tree. A context **sets** values of some parameters and **inherits** every
other from its parent; above the top it is the default of the parameter. Changing a
value in a scope, or in any context above, so reaches every context below which does not
set that parameter itself. A context below another one can drop its own value and inherit
again.

- A context computes only what it **has in view** (nodes by name) and what that needs,
  lazy or not: every other node is left alone there. The main scope computes as
  described in "Computation" and "Lazy nodes".
- A value a context sets is checked against the limits of the parameter **in that
  context**. Those of a parameter defined by a node (see "Parameters defined by nodes")
  come from that node computed in the context, which may have other limits, a default of
  its own or no use for an optional parameter there; until it is done there, they are the
  parent's. A value entered which the limits refuse leaves the parameter **without a
  value** there: it is not clamped, and the parent's value is not taken instead (one which
  is no longer allowed gives way to the default, see "Limits, choices and defaults"). An
  inherited value is checked against the context's limits too where they
  differ, and one which follows the parent's default follows the context's default.
- Conditional bindings choose their branch in each context by its values and by the
  results of deciding nodes there (see "Conditional bindings"), so contexts may have
  different branches in use.

### Shared results
What is computed is a node **with the values of exactly the parameters its result depends
on**: those upstream of it, under the branches those values choose, and what its queries
of the database give (see "Results that are kept"). Contexts which agree on these values
share one computation, whatever else they differ in:

- a node which does not depend on a parameter a context sets is computed once for the
  root and that context; two contexts setting the same values share everything;
- what a context sees of a node is the state of that shared computation: running, done,
  failed, blocked or cancelled in every context sharing it;
- **Recompute** in a context computes that result again, and what is downstream of it,
  so in every context sharing it: same values, same result. Recompute is for what Plexure
  cannot see change;
- a call waiting for confirmation is of the computation: confirming it in one context
  confirms it in every context sharing it. A context may also run some `confirm` nodes
  without asking (those a job includes);
- **Clear** is per node, as stored results are: it removes what is kept of the node and
  of what depends on it for all values, so for all contexts (see "Origin, recomputing and
  clearing"); nodes whose table was made again are computed again in every context.

When a context is dropped, or its values change, what no other context still shares goes:
a run of it is stale (and asked to stop if it can be cancelled, see "Cancellation"), and a
result is forgotten unless `cache` keeps it. A `persist` result is stored as always, also
that of a stale run.

### Scopes of the session
The session keeps the **scopes** of each file it holds: named sets of values in a tree
with any number of top-level scopes, like directories whose files are named after the
parameters. Every UI of the session and the command line see the same tree. Each scope
is a context of the engine, below that of its parent; the top-level ones are below the
engine's root, which sets nothing and computes nothing.

- A scope **sets** some parameters and, below another scope, **inherits** the others: the
  value of a parameter in a scope is found by looking from it upward until a scope sets
  it. A scope made below another one sets nothing.
- A **top-level scope** starts with the defaults as values of its own (of the
  `Parameter`, else of Python, or what a defining node returned). They are copied the first
  time the scope has the parameter: when the file is loaded with it, when the scope is made
  or moved to the top, or when the defining node first says one there. A copy does not
  change when the default in the code does, or when the node computes another one; see
  "Reset to default" under "Scopes". A parameter without a default has no value there until
  one is entered, and what needs it waits.
- **No value is taken away**: a parameter which has one cannot be unset.
- A scope is named by a **path**, `parent/child` (paths start at the top; a leading `/` is
  ignored). Names are not empty, have no `/`, and are unique among siblings.
- When a file is loaded, `Default` is made if there is no top-level scope of that name.
  Otherwise it is nothing special, but it is the **main scope**: the one that computes
  every node not on demand, whose values the commands without a scope
  set, below which `--with` contexts and jobs without a scope go, and which the browser
  nodes are of. It stays the main scope when renamed or moved. When
  it is deleted nothing is, until `Default` is made again by a command without a scope or
  by loading the file again.
- **Moving** a scope puts it, with what is below it, below another scope or at the top;
  everything below then inherits from its new parent. It is refused below itself and
  next to a scope of the same name. **Renaming** is refused for a name a sibling has.
  **Deleting** moves what was below it, scopes and the contexts UIs made, up to its
  parent (a scope whose name a sibling there has becomes `name (2)`; contexts of a
  scope at the top go below the main scope, else they only have the defaults). It is
  refused while a job uses the scope (see "Jobs"), naming the jobs; a job without a
  scope uses the main one.
- **Scopes made for tabs** ("Pin values" and "Duplicate tab", see "Values per tab") are
  scopes like any other, which the session also deletes: once no tab of any UI is pinned
  to one any more and no UI has it selected. Each UI names itself to the session (kept with what the UI keeps) and
  says which scopes it uses (those its tabs are pinned to, and the one it has selected),
  and which it released because a tab was closed, unpinned or moved, or another scope
  selected. **Quitting a UI releases nothing**, so that its tabs find their
  scopes again. Such a scope stays if it was **renamed** (it is the user's from then on),
  has **scopes below** it, is used by a **job**, or a UI which is there shows something of
  it in a tab of its own. When one goes, the made scope above it goes too if nothing keeps
  that either. What a UI never says again (its stored state was discarded) stays until
  deleted by hand. Which UIs hold a scope is kept with the scopes.
- The values, and the nodes debug display is on for (by name), are kept per file in the
  database of results (`plexure_scopes`, one
  document per script, like the jobs; nothing is written while the file has only the
  `Default` the session made and no default to copy), by label and type of the parameter, so a value outlives
  reloads and parameters which are gone for a while. A `.git` clone shares them like it
  shares results. What the user enters, a row selected or a plot's callback sets is
  taken into the tree whenever the session publishes. The values a UI used to keep
  for the inputs are not kept by it any more.
- Computing: only what is in view in a scope is computed there, and what that needs
  (UIs say it with `demand` in the scope's context, those of several UIs together); the
  main scope also computes the nodes nobody has in view. A headless session therefore
  behaves as it did.

### What is per context
- Setting a value, using the parent's again, selecting a row (`@select` and tables of stored results,
  see "Selecting from results"; the parameters set are those of the context, and the
  selection is kept per context), Recompute, Resume, Confirm and what is in view.
- **Debug display** is kept by the scopes: a node with it on in a scope is debugged there
  and in every scope and tab below it (a context agreeing on its values and debugging it
  shares its computation, one which does not debug it does not), and never in jobs or
  hidden contexts. Of the main scope only: **editing metadata** (changes, drafts, Save and
  Revert; what a node querying a table is given is read with the values of its own
  context, and editing is of the key values of the context it is made in), recent
  values (what is entered in a context is not remembered), and unselecting. What the callbacks of an interactive plot set (`setter`) is set in the
  context the plot is shown in (see "Values per tab").
- **Browser nodes** are computed by browsers for the main scope only. In other contexts the
  server computes them itself (see "Nodes in the browser").

**Hidden contexts.** For an input which overrides parameters (see "Overrides") the engine
makes a context of its own below the context of the node taking it, which sets the
overridden values: one per context and set of overrides which some node there needs (or
has computed), shared by all such inputs, and dropped with that context, when nothing
there needs it any more, or when the graph changes. It computes the sources those inputs
take, with what they need, and has the priority of the context above it and the `confirm`
nodes it runs without asking. Hidden contexts are in no snapshot and take no actions:
what is done in a context is done in its hidden ones too where it concerns them (confirming
a call or resuming a node they wait for), runs in them count as runs of the context above
(see "Runs"), and what drops or computes again a result of one also does so for what the
context above took from it. Their ids, from `3 << 30` (`FIRST_HIDDEN_CONTEXT`) on, are never
given to a context of a client (from 1 up) or of the session (jobs, from `1 << 31` on).

**Priority.** A context is a foreground one or a background one; those of jobs are
background ones, all others foreground ones. A background context starts a computation only while nothing a
foreground context (the main scope among them) wants is running; one which it started goes on
when foreground work comes. Results found in memory or in the database are taken
meanwhile.

### Contexts of frontends
A UI and the command line make contexts of their own with actions (`POST /action` on the
web):

| Action | Does |
| --- | --- |
| `set_context {id, parent, values}` | Makes a context, or replaces it: below `parent` (`0`, the main scope, by default, a scope, or another context of the UI), setting `values`, a list of pairs of a parameter and its value as text (`null` sets none). Ids are the UI's own, any but `0`. A context which cannot be made (an unknown parent, one below itself) is not made. |
| `drop_context {id}` | Drops it and the contexts below it. |
| `unset_parameter {key, context}` | Has the context, or the scope, inherit the parameter again. Nothing in a top-level scope. |
| `set_parameter`, `select_row`, `recompute`, `resume`, `confirm`, `demand` | Take a `context`, the main scope if left out (`0`), so a client which knows nothing of contexts acts on the main scope. Of a context or scope, `demand` says what it has in view, by name. |
| `set_debug {scope, node, on}` | Turns debug display on or off for the node called `node` in the scope `scope` (its id) and below it. |
| `create_scope {parent, name}` | Makes a scope below the scope `parent` (an id of a scope; left out at the top). |
| `rename_scope {id, name}`, `move_scope {id, parent}`, `delete_scope {id}` | As "Scopes of the session" says. What cannot be done is not, and the session says why on its standard error. |

A scope is named in the `context` of an action, and as the `parent` of a context, by the
id of its own context (`context` in its snapshot, `1073741824` and the scope's id).
Contexts of UIs have ids below that; the main scope is also what `0` names.

The query of a frame of an interactive plot (`POST /query?client=ID` on the web) also
takes a `context`: what the callbacks of the plot set is set there.

Snapshots have `scopes`: every scope of the file, each after its parent, siblings by
name, the same for every UI: its `id`, `context`, `name`, `parent` (an id of a scope,
left out at the top), `path`, whether it is the main one, the `values` it sets itself, its
effective parameters (`params`) and the state of every node there (`nodes`), `cached` and
`selected` as the snapshot has them for the main scope, whose are the fields of the
snapshot itself. Snapshots also have `contexts`: those the UI they are for made, parents first, each with its
`id` and `parent` (as the UI calls them), the `values` it sets, its effective parameters
(`params`, with their values, limits and use there) and the state of every node there
(`nodes`). It is left out when there are none. A UI never sees the contexts of another,
and ids of different UIs do not clash: the session maps them.

- In the web UI a browser tab makes contexts only while its stream of events
  (`GET /events?client=`) is open; when its last stream ends they are dropped, in every
  file the session keeps. The page makes them again, parents first, with what they had in
  view, when its stream opens again. `/state.json` has no contexts.
- Contexts belong to the file they were made in, which was shown then. A file whose
  session is kept (see "Sessions of other files") keeps its contexts while another is
  shown; a file opened anew has none.
- After a **reload**, each context is set again with the values of the parameters which
  are still there (by label and type, as values are kept, see "Keeping state") and what it
  had in view. A context setting a parameter which is gone is dropped, with those below
  it; the UI learns it from the snapshot.
- Contexts of UIs are not saved: after a restart there are none, until the UI makes
  those of its scopes and tabs with fixed values again, parents first (see "Scopes" and
  "Values per tab"). The scopes of the session are (see "Scopes of the session").
- The web page posts what concerns contexts other than the main scope (making, dropping and
  acting in them) one after the other, so that the server gets a context before what is
  done in it.

## Jobs
A **job** computes nodes for many values of their parameters, to fill the memory cache
and the database or to write their images and plots to files (see "Exports of jobs"), in
the background and without changing the values of the inputs.

- **Targets**: one or more nodes, only among those with `cache` or `persist` (others would
  drop their results), or those with an export (see "Exports of jobs"), which use their
  result before that. Nodes upstream of them are computed as needed whatever they keep.
- **Axes**: of the parameters the targets depend on, on any branch of their conditional
  bindings (a condition and the parameters of every branch), some are given values: a
  list, a range of numbers (`start + i * step` up to `stop`, which is included if hit,
  rounded to the digits they are written with), every choice (of a `bool`, an enum, a
  `Literal`, or `choices`), or the recent values (`keep_recent`). Values are checked
  against the limits of the parameter before starting; the job does not start if one
  is refused. Parameters not given values have the values of the job's scope (see
  "Scope" below); an automatic job follows them, one run once keeps those it started
  with. The Cartesian product of the values is computed, in the order
  the parameters were added, the last changing fastest. More than 1000 combinations
  need confirming (the editor asks, the command line wants `--yes`).
- **Nodes to be confirmed**: every `confirm=True` node a job would run (a target, or
  upstream of one on any branch the combinations can choose), whether or not it keeps
  results, has to be included explicitly. A job cannot start or be saved while one is
  not; including one confirms its calls in every combination of the job.
- **Running**: each combination is a background context below the job's scope (see
  "Contexts"; "Scope" below), with the combination's values, the included nodes
  confirmed and the targets in view, dropped when every target is done, failed or
  cannot be computed, and its exports written. At most `parallel` combinations (set in the editor, 1 by default)
  are underway at a time. A combination already kept costs nothing; one equal to the
  values of its scope shares their results. A failed combination is counted and told
  (its values and why), the job goes on.
- **Low priority**: a job starts combinations only while nothing a foreground context
  wants is running. When such work comes, it starts no new combinations, and none of
  their computations, until it is done; what was started finishes and is not cancelled.
- **Once or automatic**: a job is run once (started from the panel or the command line;
  it stays listed, finished, until dismissed) or automatic: saved by the session
  with the file, in the database of its results (the table `plexure_jobs`, made when the
  first one is saved, also for a file without `persist` nodes; one row per job, as JSON),
  so that it works from the command line and for every UI, and run whenever the session
  is idle. A session loads the saved jobs when it first shows the file. Saving and deleting
  are refused to web clients who may not change the root. After a reload (nodes and parameters are found by
  name, and by label and type; what is gone is left out with a warning in the panel),
  after a Recompute or a Clear of a target or of a node upstream of one, and after a
  restart, an automatic job goes over its
  combinations again, which computes only what is missing; so does a change of the values
  in effect in its scope (in the scope or above it, or moving the scope), but not of those
  its axes set. A `confirm` node which
  becomes reachable after a reload stops it, with a problem shown, until it is included.
- **Scope**: a job has a scope (`Job::scope`, by the scope's id, saved with the job): the
  UI makes it the scope shown in Control when the job is made and has a choice of the
  scopes there are; `plexure job --scope PATH` names it by its path (made if missing,
  after the job has been checked). Without one it is the main scope. Combinations set
  only the axes and take every other value from the scope. A job run once keeps the
  values its scope had when it started, whatever is set there later; moving the scope
  moves the combinations with it. A scope a job uses cannot be deleted: the refusal names
  the jobs, which are never deleted with a scope. Jobs declared in the code of the file use the main scope (see "Jobs in the code").
- Jobs are per file. Those of a file which is not shown do not start combinations.

### Jobs in the code
A file declares jobs with `plexure.job(name, *, targets, confirmed=(), axes=None,
exports=None, base=None, automatic=False, parallel=1)` at its top level, next to the
nodes. The fields are those of `Job`: `targets` and `confirmed` are node functions,
`axes` a dict (in the order of the axes, the last changing fastest) from a `Parameter`,
a node defining one, or a label (as `plexure job` names parameters: the label of an
explicit parameter, or `node.input`) to the values, `exports` a dict from nodes to a path
pattern or `plexure.Export(path, width=, height=)` (the size of a plot, both or neither;
`""` is the default pattern), `base` a directory. The values of an axis are a list (as
entered; an enum member is its name, a number its text), `plexure.Range(start, stop,
step)`, `plexure.ALL` (every choice) or `plexure.RECENT`. A call is not a node or an
edge: the graph does not change.
- **Reported by the worker**: after importing, `plexure.jobs()` (the binding keeps them with
  the global graph, `clear_graph()` drops them) is sent with the `loaded` event as `jobs`:
  each a `Job` without an id and the `problems` the binding found (an object which is not
  a node, a `Parameter` bound to no input, a label which names no parameter or a value
  the parameter cannot have, a name which another job of the file has too). A call with
  arguments of the wrong type, an empty name, `parallel` below 1 or a size outside
  50 to 8192 raises, as any call does; nothing else does, so the file loads whatever is
  wrong with a job.
- **Identified by name**: the session replaces the jobs of the code (those with `from_code`
  set) on every load, by name. One whose definition is unchanged goes on where it is
  (progress, what is underway); one which changed starts over, with the id it had; a new one
  gets an id no job has (ids of jobs which went are not given again in the session); one the
  file no longer has is ended. They are not saved in the database, and a saved job
  with the same name is kept beside them: nothing is renamed or hidden.
- **Running**: those with `automatic` start as saved automatic jobs do (when the session
  is idle, again after a reload, a Recompute or a Clear of what they compute); the others
  are listed as `idle` ("not started") until run (`run_job {id}`, "Start" in the panel,
  `plexure job run ID`), which also runs a finished or underway one again from the first
  combination. Pause and resume work as for any job. Cancel stops a job of the code and
  puts it back to idle; it is not forgotten. They run in the main scope (without
  `Job::scope`, whichever scope that is when they run, made if it is gone); they do not keep
  that scope from being deleted.
- **Problems**: a job with problems, or whose `Job::resolve` fails, is listed with them
  (`problems`, `broken`) and cannot be run until the file is fixed; `run_job` refuses it,
  naming them.
- **Not changed there**: `save_job` of a job with `from_code` or the id of one, and
  `delete_job` of one, are refused (the session says the job is defined in the code).
  The Jobs panel marks them with 📄 (hover: the file they are defined in), shows what
  they compute, and has Start (Run again, Restart), Pause/Resume, Cancel and "Duplicate"
  but no Edit, Delete or Dismiss; Duplicate opens the editor on a new job like it (not
  automatic, named "NAME (copy)") which is saved or started like any other. `plexure job`
  lists them as "from the code", and an idle one as "not started".

### Exports of jobs
Images, plots and tables are written to files the user names, once or whenever they change. An
**export** of a job (`{node, path, plot}`) names a target which returns an image, a
plot (a `PIL.Image`, `plexure.Image`, an `@image` array, matplotlib, plotnine or a
composition) or a table (a Polars data frame, or an array of one or two axes) and a path pattern, which may be empty; every combination writes its file. Results which are
inside structured values, overlays drawn on images and plots drawn by plugins are not
written; an interactive plot is written as the code draws it, not at the tab's zoom.

- **Base directory**: `Job::base` (`base` in the JSON), by default the root of the session
  (`None`: the directory the file browser shows, so it follows a change of root); a
  chosen directory below the root is kept relative to it, one elsewhere absolute. Patterns
  are relative to it. Web clients who may not change the root may only choose and write
  below the root.
- **Paths** (patterns) stay below the base directory: no `..`, no root or drive. `/`
  separates directories, which may have placeholders (`{method}/f{frequency}/spectrum.png`)
  and are made as needed. `{node}` is the
  node, `{label}` the value of the parameter with that label as entered, for each
  parameter the job has an axis for (`{{` and `}}` are braces), and `{index}` the number
  of an image in a batch: every image of a batch is written, and a path for a batch
  needs `{index}`. In values `/`, `\`, `:` and control characters become `_`, and a
  value which is `.` or `..` becomes `_`. An empty path means the **default pattern**,
  which is not stored (so it follows the axes): `{node}`, then `_{label}` for each
  parameter with more than one value in the job in the order of the axes, then `_{index}`
  for a batch, then `.png`; `{node}.png` for a job of one combination. The extension chooses the format: `.png`, `.tif` or `.tiff` for
  images and plots, `.svg` for plots only. Images are written as the view shows them,
  `vmin` and `vmax` applied, 8 bits per channel (one for gray, two with alpha, three,
  four; TIFF has no gray with alpha, which is written as RGBA); plots are written as
  the figure's own picture, or at `plot`'s size, or as SVG.
- **Tables** are written as `.csv`, `.tsv`, `.parquet`, `.arrow` or `.feather` (the Arrow
  IPC file format), `.json` (a list of rows), `.ndjson` or `.xlsx`; the default pattern ends
  in `.csv`. The whole table is written, at full precision: what the tab hides, its sort
  order and formats do not count. The worker writes the file: data frames with their own
  library (`.xlsx` of pandas and PyArrow through pandas)
  (CSV and TSV refuse nested columns, of pandas they are written as text; `.xlsx` needs `xlsxwriter`), arrays with all their
  columns, named as in the tab, as CSV, TSV, JSON or NDJSON without Polars (dates and
  durations as text; `NaN` and infinity are null in JSON), and as Parquet, Arrow or Excel
  only where the script has imported Polars. A table inside a structured value is not
  written. The bytes go to the session like pictures (`ImageQuery::file`).
- **Refused** when the job is saved or started, with the reason: a node which is no
  target or returns no image or plot, an extension that does not fit the node (SVG of an
  image), a placeholder that names nothing, no `{index}` for a batch, a pattern which
  leaves the base directory, a parameter which takes more than one value in the job and
  has no placeholder in the pattern ("`{frequency}` is missing: the 5 values of frequency
  would write the same file"; in a directory it counts), and, after that, two
  combinations or exports with the same file (values which become the same once `/`, `:`
  are replaced).
- **Writing**: when the targets of a combination are done, the session asks the worker for
  the pictures (`ImageQuery`) like a tab would, encodes them (Rust, `png` and `tiff`) and
  writes them; the combination's context, which keeps the results, is dropped after that.
  A file already as it would be is left alone (its time does not change), a file is made
  whole or not at all. A file which **exists with other bytes is not overwritten**: it is
  kept **pending** (path and encoded bytes, in the memory of the session, per job) until
  the user confirms or discards it; a pending file is replaced by a newer one for the same
  path (an automatic job going over its combinations again), and dropped with the pass
  (Cancel, a new start, deleting the job) and when the session ends. The status has the
  number pending per export and the list of pending files (path relative to the base,
  node and combination). `confirm_exports {job, paths}` (`paths` absent: all of the job)
  writes them, `discard_exports {job, paths}` drops them; both are refused to clients who
  may not change the root. A failure (the path, the encoding, the worker) fails that export of
  that combination, not the job: the status has, for each export, how many files were
  written, were unchanged and failed in this pass, and the latest failures.
- **Automatic jobs** keep their files up to date: after a reload, a Recompute or a
  Clear they go over their combinations again and rewrite what changed.
- **From a tab** (see "Export from a tab"): an exporter is a job of one combination, which
  fixes every parameter its node depends on in use, the conditions which choose its
  branches included, to the value the tab shows. `StartJob` and `SaveJob` carry
  `freeze`, the client's id of the context whose values are fixed (0 is the main scope's); the
  session replaces the axes by one value each (parameters a node defines are not fixed:
  they follow from the others). Changing the inputs afterwards changes nothing.
- **Web clients** who may not change the root (see "Changing the root") may start jobs
  but write only below the root: the base directory and paths are checked when it starts
  and again when a file is written (links followed); saving and deleting jobs and
  confirming or discarding files is refused.
- **Jobs panel** (View menu, and "🔁 Job…" in the "…" menu of a node which keeps
  results, which opens the editor with that node): each job with its progress (done
  of total, failed), what is underway, its failures and problems; Pause/Resume,
  Cancel (once) or Dismiss (finished), Edit and Delete (automatic). The editor has the
  targets, the scope (a choice while the file has several, the scope shown for a new
  job), the nodes to be confirmed, the parameters the targets offer with their
  values, the number of combinations, "At once", "Automatic", and Start or Save. For the
  targets which are images or plots it has the base directory (its path, "Folder…" and
  "Root", the root by default) and for each a checkbox "Export", which shows a field for the
  pattern, empty with the default pattern as its hint, a row of buttons for the
  placeholders (`{node}`, `{index}` and the label of each parameter of the axes; a click
  inserts one at the cursor, at the end if the field was not used), and the whole path of
  the first file (the base directory made absolute, as the session will) with the reason
  beside it if the pattern is refused (Save and Start are disabled meanwhile). Every job
  of the Jobs tab, those of the code too, shows that whole path for each of its exports. A job with pending files shows a row
  for each, with the confirm button (✔, like that of nodes asking to be confirmed) and a
  discard button, and "Confirm all (N)" and "Discard all"; the export window of a tab, once
  the job is sent, stays open with the same rows until the job has finished with nothing
  waiting. `plexure job` lists pending files, `plexure job confirm ID [PATH…]` and
  `plexure job discard ID [PATH…]` write or drop them (all of the job without paths).
- **Export from a tab**: the context menu of an image, plot or table tab (not of values,
  plugin views, stored results or things inside a structured value) has "Export…" and "Add exporter…". The window has the base directory
  (the root by default, "Folder…" picks another), the file pattern (empty, with the default
  `{node}.png`, `{index}` added for a batch, as its hint), for a plot its own size or a fixed one,
  the `confirm` nodes the result needs (to be ticked), and the whole path of the first file,
  or what is refused. "Browse…" beside the file field opens the file picker in save mode
  (the extensions of the format, `.svg` too for plots): the folder picked becomes the base
  directory and the name the pattern, which stays relative to it; typing works as well. The
  placeholders are buttons below the field, as in the job editor. "Export" starts a job once and "Add exporter" saves an automatic one,
  named like the tab, both with `freeze` set to the context the tab is shown from (its
  fixed values, else its scope's) and the target's parameters fixed to what that
  context has. The job editor has a checkbox and pattern field for each target which is an
  image, plot or table.
- The **Runs** view marks the runs of jobs with 🔁, whose hover names the job and
  the combination; `plexure runs` adds `[job NAME: VALUES]`.
- Actions: `save_job {job, freeze}` (an automatic job of the file shown: with the id of a saved
  one it replaces it, else the session gives it an id), `delete_job {id}`,
  `start_job {job, freeze}` (once, with an id the session gives), `pause_job {id}`,
  `resume_job {id}`, `run_job {id}` (a job the session lists, from its first combination), `cancel_job {id}` (which also forgets an
  automatic job; one of the code only stops). A job is `{id, name, targets, confirmed,
  axes: [{label, ty, values: {kind: list|range|all_choices|recent, …}}], automatic,
  parallel, exports: [{node, path, plot}], base, scope, from_code}` (`scope` is the id of a scope, left out for the main
  one; one which is not there makes `save_job` and `start_job` fail). Snapshots have `jobs`, the status of each job of the file shown:
  the job, `scope` (its path, if it has one), `total`, `done`, `failed`, the latest `failures`, `paused`, `current` (the
  combinations underway), `problems` and `broken` (it cannot run), `idle` (a job of the code not started), `exports` (per export
  of the job: `written`, `unchanged`, `pending`, `failed`), `export_failures` and `pending`
  (the files waiting for the user).

## Supported data types
Only `float`, `int`, `bool`, `str`, `pathlib.Path` (see "Paths") and types with choices (see
below) are fully supported, plus these node outputs:
data frames of Polars, pandas and PyArrow (see "Data frames"), numpy, torch and jax arrays of one or two axes
(see "Arrays as tables"), PIL images (`PIL.Image.Image`), `plexure.Image`,
arrays of nodes decorated with `image`, matplotlib figures, plotnine plots, ImGui views (see
"ImGui views") and structured values (see
below). The graph view works with any type. In the live
output view, parameters and nodes of other (or unknown) types are listed grayed out with
the message "unsupported data type: X".

- Nodes of an unsupported type are still computed, so that nodes downstream of them
  work; their errors are shown.
- A parameter of an unsupported type cannot be filled. Nodes depending on it run only if
  Python has a default for each input bound to it; otherwise they are waiting for input.

## Choices: enums, flags and literals
Subclasses of `enum.Enum` (also `IntEnum`, `StrEnum`, ...), of `enum.Flag` (also
`IntFlag`) and `typing.Literal[...]` annotations can be parameters and node outputs.

As a parameter the value is chosen from a dropdown. Functions
receive the enum member or literal value itself.

- Enums are listed by member name, without aliases, in the order of definition.
- A literal is listed as the string itself, an enum member by name and anything else (and
  the empty string) as its `repr`. If that makes two look the same, all are shown as
  `repr`.
- For flags any number of members can be ticked, and the dropdown stays open until
  clicked outside. None ticked is the value with no flags, which differs from unset.
  Members combining others are not listed.
- A Python default prefills the dropdown, if it is one of the choices. For an explicit
  parameter the choices are those of its type, whatever the inputs are annotated.
- A chosen value is kept on reload if the choice still exists, else the default applies.

As an output, an enum member is shown as `Colour.RED`, flags as `Mode.READ|WRITE` (none
as `Mode(0)`), and the same inside structured values. An output that is not a member of
the annotated enum, or not one of the annotated literal values, gets the type warning.

`Optional[...]` or other unions of these are not supported.

## Structured values
Nodes can return dicts, lists, tuples and subclasses of those (such as named tuples and
`TypedDict`s), pydantic models and dataclasses, annotated as such (`dict`, `list[int]`,
`tuple[int, str]`, `MyModel`, ...). They can contain each other to any depth. They cannot be parameters. Only the type of the whole is
checked against the annotation, not those of the elements.

A pydantic (version 2) model is shown with the fields its `repr` shows: its fields and
computed fields, without those with `repr=False`, and extra fields. A computed field that
raises shows its error. Pydantic is an optional dependency (`plexure[pydantic]`).

A dataclass is shown in the same way, with the fields its `repr` shows, in the order of
`dataclasses.fields`; a field which was never set shows its error. The dataclasses of
Plexure itself, such as its shapes, are not taken apart. A dataclass is shown but not
stored: a `persist` node returning one, or holding one, keeps nothing of it, and it cannot
be given to browser nodes. Other objects are shown as text.

The output table has a "Show value" button (and a short preview in the node's menu), which
opens (or closes) a tab with the value as a tree. Several can be open at once.

- Each entry shows its key (`repr` of a dict key, index, or field name), its type and its
  value; entries with children show how many there are.
- Clicking the name or triangle of an entry opens or closes it. Entries up to two levels
  deep with at most 20 children start out open.
- Of a large collection the first 100 children are shown, "Show more" adds 100 more.
- Data frames and images inside have their own "Show table" and "Show image" button,
  opening the same tabs as for outputs. Arrays of one or two axes have "Show table", the
  others are only images with the `image` decorator, which then applies to every array inside; if the whole result can be seen as
  images (such as a list of equally shaped arrays with `dims` having `B`), it is instead.
- What is open is kept across recomputations.

The tree shows the value as it was returned: changing a dict or list in place downstream
does not change it (other mutable objects inside are not copied). The data stays in the
Python worker and only what is open is sent to the UI, so large and self-referencing
values stay responsive. Deeper than 100 levels, values are shown as text.

## Data frames
A node can return a data frame of Polars (`polars.DataFrame`), pandas
(`pandas.DataFrame`) or PyArrow (`pyarrow.Table`); downstream nodes receive it like any
value. Those of Modin and cuDF are handled the same way, but are not tested. It cannot
be a parameter. The libraries are optional dependencies (`plexure[polars]`,
`plexure[pandas]`, `plexure[pyarrow]`); all but Polars need `narwhals`, which the last two
bring. Lazy frames (a Polars `LazyFrame`, DuckDB, Ibis, Dask) are not data frames: the
node collects them.

- **Conversion:** an input annotated with a data frame of another library than the one it
  is given (`df: pl.DataFrame` bound to a node returning pandas, also `| None`) gets it
  converted, in the run of its node, just before the call and after `transform`. Without
  such an annotation it gets the value as it is. What cannot be converted, such as a
  mixed `object` column of pandas, fails the node. Conversions involving pandas need
  `pyarrow`.
- **pandas index:** unless it is the plain `0, 1, 2, ...` without a name, it is shown,
  exported and converted as columns (`index` for an unnamed one). Column names are shown
  as text, and a repeated one as `name (2)`.
- **Missing values:** of pandas, `NaN` is a missing value.
- **`query()`** (history and tables of metadata) gives the library the input is annotated
  with; a table of metadata with a shape can only be a `polars.DataFrame`.
- **`persist`:** a stored result is read with the library of the current return
  annotation. Changing to another library makes the table of stored results no longer
  fit, as other changes of the node's fingerprint do.
- **Browser nodes** only know Polars.

The output table has a "Show table" button (the size of the data frame is in the node's
menu), which opens (or closes) a tab with the table. Several can be open at once.

- Clicking a column header sorts by that column: ascending, then descending, then the
  original order again. Nulls come last. One column at a time.
- The "Columns" menu hides and unhides columns, one by one or all at once. It also has
  "Fit columns" and a checkbox "Hide row numbers" (the column of row numbers on the left;
  rows are still selected by a click anywhere on them). Its checkbox "Show column types"
  (also "Column types in tables" in the View menu) is one setting for every table of
  data frames, results and stored results, saved with the global state: unticked, the
  header is one line, the type is in the hover text of the name, and fitted widths and
  default widths do not count it. Statistics and the Database panel show no types.
- Dragging the right edge of a column header resizes the column (between 30 and 1000
  points); a double click on that edge, or "Fit columns" for every column shown, fits it to
  the header, the type and the cells of the rows loaded (not all rows). Widths are by column
  name; a column without one has a width from its name and type.
- A float menu appears when some column holds floats (Polars `Float32`/`Float64`, numpy
  floats, stored floats). It chooses, for this tab, "Auto" (the text of the worker), a
  fixed number of decimals or scientific notation with a number of decimals (0 to 15).
  It is done in the UI on the text of the cells (`FloatFormat`, `plexure-core/src/table.rs`),
  so it works the same for stored results; `nan`, `inf`, empty cells and text which is not
  a number stay as they are. It also applies to every number of Polars `List` and `Array`
  columns of floats, however deep (a number cut off with the cell stays as it is); structs
  are left alone. Formatted columns are right aligned; copying copies what is
  shown. The choice is kept with the tab across restarts.
- Dates, times and durations: columns of Polars `Date`, `Time`, `Datetime` (any unit, with
  or without time zone) and `Duration`, and numpy `datetime64`/`timedelta64` (units from
  years to nanoseconds, `NaT` is null), are shown exactly, nanoseconds included. The
  worker sends the integer the data keeps (days, nanoseconds since midnight, counts of the
  column's unit) and the dtype says how to read it; the UI writes it
  (`Temporal`/`TimeFormats`, `plexure-core/src/table/temporal.rs`, with `jiff`, so
  that stored results, the web UI and the native UI agree). A "Times" menu appears when a
  column is temporal, with a section of presets for each kind present (no format patterns),
  the first being the default: datetimes as `2024-03-01 12:34:56.123456` (digits as needed,
  the zone's abbreviation after it, `CET`), to seconds, ISO 8601 / RFC 3339
  (`2024-03-01T12:34:56.123+01:00`), Unix s, ms, µs or ns (exact decimals); dates as
  `2024-03-01`, `Fri 1 Mar 2024` or Unix days; times as `12:34:56.123456`, to seconds or
  since midnight in s, ms, µs or ns; durations as `1d 02:03:04.5`, `1d 2h 3m 4.5s`, ISO
  8601 `P1DT2H3M4.5S` or the total in s, ms, µs or ns. A total has as many decimals as it
  needs ("Auto"), or a fixed number (0 to 15, halves away from zero, computed exactly);
  the float format of the table does not apply to it. A datetime with a time zone is
  shown in its own zone (the time zone database is the system's, and bundled in the web
  UI) or, as chosen under "Time zone" in the menu, in the local zone, in UTC or in another
  one picked from a searchable list; one without is a civil time, which is never converted
  and shows no zone. A cell
  which is no integer, or out of range (years -9999 to 9999), stays as the worker sent it.
  Numeric formats are right aligned; copying copies what is shown; the choice is per tab
  and kept across restarts. Sorting, selecting and the values a selected row sets are
  those of the underlying data (the latter text).
- Cells show the value as text, cut off after 200 characters; nulls show as `null`.
- Sort order, hidden columns and widths are kept (by column name) when the node is recomputed or
  the file reloaded. They are per table tab, so each browser tab has its own.

The UI stays responsive however many rows there are: the data stays in the Python worker,
which sorts it, and only the rows around those in view are sent to the UI. Sorting a very
large data frame takes a moment, during which a spinner is shown.

## Copying a table
"Copy" in the bar of a table tab, and "Copy table" in the tab's context menu, put the whole
table on the clipboard as HTML (which Word, PowerPoint and Excel paste as a table) and as
tab-separated text. It is as the tab shows it: its sort order, the columns not hidden, the
formats of floats and times, long texts cut as in the cells; null cells are empty, and there
are no row numbers. Numbers have a decimal point. Above 100 rows the user is asked first
("Copy N rows"). The rows are fetched in pages of 1000, with a count and "Cancel". It works
for data frames, arrays and stored results; there is no selection of cells. A browser gives
a page the clipboard only over HTTPS or on `localhost`, and may refuse when the click was
too long ago: a window then offers "Copy now".

## Arrays as tables
A result which is a numpy array, a torch tensor or a jax array of one or two axes, and
not decorated with `image`, is shown like a data frame, with the same "Show table" button
and tab (the data stays in the worker, and only the rows in view are fetched). The
annotation does not matter, though one of numpy (`numpy.ndarray`, `NDArray[...]`) also
makes the button there before there is a result.

- The worker finds them by the class: `numpy.ndarray` itself (not subclasses such as
  masked arrays) and classes of modules `torch`, `jax` and `jaxlib`, without importing
  those. Torch tensors are detached and moved to the CPU, and everything is copied, so
  that changing the array downstream does not change what is shown. A result which
  cannot be read as a numpy array (such as bfloat16) is shown as text.
- Data types shown: booleans, integers, floating point and complex numbers, text and
  bytes, dates and time differences. Arrays of objects or structured data types, and
  those with no axis or more than two, are shown as text (the output text of one with
  more axes says its shape). Choosing a part of one with a node of the user is how to see it.
- One axis is one column, `value`; two axes make a column per column, named by its index.
  Only the first 1000 columns are shown (the node's text says so). Row numbers are those
  of the table. Each column has the data type of the array.
- Dates and durations (`datetime64`, `timedelta64`) are sent as integers and written by
  the "Times" menu, like those of data frames.
- Cells are `str()` of the numpy value, so floats are shown with the digits they need for
  their own data type (a `float32` `0.1` is `0.1`), `nan` and `inf` as they are.
- Sorting is not offered (`TableInfo::array`): the headers are not buttons. Neither can
  rows be selected (`@select`) by an array. Hidden columns are kept like those of data
  frames.
- Arrays inside structured results (without `image`) are tables, with a "Show table"
  button in the tree.
- `image` takes precedence: with it, an array is only shown as an image.

## Images
A node returning a PIL image, annotated `-> PIL.Image.Image`, shows it as an image.
Arrays are only shown as images on request, with the `image` decorator, which like
`bind` goes below `node`:
```python
import numpy as np
from plexure import node, image

@node()
@image(dims="BxHxWx3", vmin=0, vmax=255)
def img() -> np.ndarray:
    ...
```
- `dims` (required) names the axes of the array in order, separated by `x`: `H` (height)
  and `W` (width), optionally `B` (batch) and optionally the number of channels: 1
  (gray), 3 (RGB) or 4 (RGBA). Examples: `HxW`, `HxWx3`, `Bx1xHxW`, `Bx3xHxW`.
  Mistakes in it are reported when the file is imported.
- `vmin` is shown as black and `vmax` at full intensity; values outside are clipped and
  NaN is shown as `vmin`. They default to the limits of the data type for integers and
  to 0 and 1 for booleans and floating point numbers. For RGBA they apply to alpha too.
- Anything `numpy.asarray` accepts works, whatever the return annotation: numpy, jax and
  torch arrays among them, with booleans, integers or floating point numbers. numpy must
  be installed. Torch tensors must be on the CPU and not require grad
  (`tensor.detach().cpu()`), and cannot be bfloat16.
- The array is passed downstream unchanged. If it cannot be shown (such as a shape not
  matching `dims`), the output table shows it as text with a warning explaining why.
- `image` also applies to a returned PIL image, which then counts as an array.

PIL images need no decorator, and there is no batch of them. Without a decorator, 8 bit
values are shown from 0 to 255, 16 bit (and mode `I`) from 0 to 65535 and mode `F` from
0 to 1. Modes other than gray, RGB(A) and those are converted to gray or RGB(A) first,
which the image tab mentions.

Neither can be a parameter. numpy and Pillow are optional dependencies
(`plexure[image]`). One image can be at most 256 MiB.

The output table has a "Show image" button, which opens (or closes) a tab with the
image. Several can be open at once.

- For a batch, "Prev" and "Next" buttons and an index field (counting from 0) choose the
  image. The index is kept when the node is recomputed.
- Scrolling or pinching zooms around the pointer, dragging pans, and "Fit" or a double
  click shows the whole image again. Zoomed in, pixels are sharp squares.
- Hovering over a pixel shows a tooltip with its position (`x`, `y`), for arrays its
  index in the array, and the exact values (before applying `vmin` and `vmax`; for 16 bit
  floating point numbers, as the same number in 32 bits). The "Tooltip" checkbox of the
  tab's bar turns it off, for all images and pixel probes at once; the choice is kept
  with the other global settings, not per image. Plots have neither the tooltip nor the
  checkbox: the color of a pixel of a drawn figure says nothing.

Only the image in view is transferred to the UI; the data stays in the Python worker.
A large one is prepared for drawing over several frames, so that the UI keeps responding;
meanwhile the image shown before stays.

**Copying.** The "Copy" button of an image or plot tab, and "Copy image" in the tab's context
menu, put the picture on the clipboard. It is the whole picture at the resolution the tab
has it in, whatever zooming and panning leave in view: an image with `vmin` and `vmax`
applied, the figure or interactive plot as last drawn (at the size of the tab), an SVG
rendered at twice its own size (at most 8192 pixels a side). Overlays, records and tooltips,
which are drawn over the picture, are not in it. Views drawn by plugins cannot be copied.
Browsers only give a page the clipboard over HTTPS or on `localhost`.

### Overlays
Shapes can be drawn on images. They are dataclasses in image pixels, `(0, 0)` being the
top left corner of the first pixel:
- `plexure.Rectangle(x, y, w, h, label=None, color=None)`;
- `plexure.Point(x, y, label=None, color=None)`, drawn as a dot of the same size at any
  zoom;
- `plexure.Polygon(points, label=None, color=None)`: closed, without holes, at least
  three `(x, y)` pairs (also an array of shape `n × 2`), which become a list of tuples.

The numbers must be finite (also numpy scalars; they become `float`),
`w` and `h` not negative, and `color` one of `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` or
`black`, `white`, `red`, `lime`, `green`, `blue`, `yellow`, `cyan`, `magenta`, `orange`,
`purple`, `pink`, `brown`, `gray`/`grey`. Others raise. Without a color, shapes are
colored by their label.

They come from two places:
- **The image itself:** a node returns a `plexure.Image`, made with
  `Image.from_numpy(array)` or `Image.from_PIL(picture)`, whose `overlays` is a list of
  shapes. Arrays need `@image(dims)`. It is shown like what it is made of, without being
  copied before; downstream nodes get the `plexure.Image` (`data`, `overlays`, and
  `numpy.asarray` works). Its return annotation is `plexure.Image`. It also works inside
  structured values. It cannot be stored by `persist` or sent to browser nodes.
- **Other nodes:** `@image(..., overlay=node)`, or a list of nodes, draws what they return
  on every image the node returns. `dims` is only needed for arrays; `vmin` and `vmax`
  need it. A node returning a `Parameter` cannot be an overlay, and a browser node only
  of browser nodes. The edge from an overlay node to the node it is drawn on is a
  `DisplayData` edge (`EdgeKind::DisplayData`): the result of one node is shown with that of
  another, for its view only. It orders and lays out the graph, passes no parameters and is
  not part of any key. Overlays are the first payload of it; the view type of the target
  decides what other nodes may show with it.

An overlay node's result is `None`, a shape or a list of shapes, drawn on every image of a
batch; or a list per image (each a list of shapes, or `None`), images beyond it having
none. The same holds for `Image.overlays`.

**An overlay is no data dependency**, though the graph has an edge for it and "what
depends on what" highlighting follows it when asked to (see "User
interface"). The image does not wait for the overlay node, gets nothing from it, and is not computed again when it changes; 🔄 and 🗑 do not pass the
edge, nor do cache and database keys. A lazy overlay node is computed while a tab of an
image it is drawn on is open. Being able to name only nodes which exist, overlays cannot
make a cycle.

The image tab draws the shapes with their labels, outlines of two screen pixels at any
zoom. Hovering over a shape adds its label to the pixel's tooltip. An "Overlays" checkbox
hides them. While an overlay node is computed again, what it drew before stays; if it
failed, waits or returned something else, the tab says so above the image, which is
shown all the same. Plots have no overlays.

### Metadata
Metadata is what the user enters about what nodes show: a class label for an image, a
rectangle drawn on it with a verdict, a rating. It is a **table**, declared once, which is
**edited** on the images of the nodes which say so, kept in the database, and **queried** by
other nodes. The shapes are those of "Overlays": `Rectangle`, `Point` and `Polygon`.

**Declaring.** `@metadata(keys, many=False)` on a `dataclass` or `pydantic.BaseModel`:
```python
@metadata(keys=[frame], many=True)
@dataclasses.dataclass
class Defect:
    where: Rectangle
    quality: Quality = Quality.GOOD
    comment: str = ""
```
- `keys` is a `Parameter` or a node returning one (`-> Parameter[T]`, defined before the
  class), or a list of them: the table is kept by their values (a record is of the values of
  all of them; records of a node's parameter follow the value the node gives). A `Parameter`
  needs a name (`Parameter[T]("name")`). An empty list
  makes one table for all values. The key columns are not fields of the model.
- `many=True`: any number of records for the same values of the keys, and for a batch of
  images (`B` in `dims`) of the same image, else one: the table has a unique key for that.
- The fields are `float`, `int`, `bool`, `str`, enums, flags and `Literal`s (`pathlib.Path`
  and `Optional` are not entered), and at most one is a `Rectangle`, `Point` or `Polygon`:
  where on the image a record is. A model without one is about the whole image. A default is
  of the type, and without one a field starts as `0.0`, `0`, `False`, `""`, the first choice
  or no flags. Fields are called by name, so pydantic validates and aliases work; the
  constraints of pydantic are not known to the UI: a value a model refuses fails what
  queries it.
- The class is the table's name: two with the same name in a file fail the import, and
  renaming one leaves its records in the database, unused. A subclass is a table of its own
  only if it is decorated.
- The table is added to the graph when a node edits or queries it, with the parameters it is
  kept by. Browser nodes cannot edit or query tables.

**Editing.** `@image(annotate=Table)` (or a list of tables, each once) on a node returning
images (`@image` with `dims`, or `plexure.Image`). Each parameter a table is kept by is
upstream of the node, or the import fails; so is a table whose class is not decorated, and
nodes editing one table which do and do not return a batch. Only the node's own result is
edited, not images inside structured values. A table can be edited by several nodes, each
showing its records for its own values of the keys.

The image tab has a tool for each table (the first is the default; a table without a shape
has one too, which only chooses it) and "Pan", Undo and Redo, Save and Revert. At the side
are two lists and one form: the overlays of the image, if there are any, then the records
of the image of every table (with its name above them), each as one line, and under them
**the form**, the one place to edit in. The form is of the selected record, else of the
selected overlay, else of a new record of the chosen tool (its label, if the table has a
shape, and its fields, kept for the next one; "Add" for a table without a shape). Choosing
a tool selects nothing; selecting a record chooses the table it is of. The tools are those
of shapes:
- Rectangles: dragging on empty space draws; on one, its inside moves and its edges and
  corners resize it.
- Points: a click (or releasing a drag) on empty space adds one; dragging one moves it.
- Polygons: clicks on empty space set corners; Enter, a double click or a click on the
  first corner closes it (with at least three). Meanwhile Backspace takes the last corner
  back and Escape gives up. Dragging inside moves a polygon, a corner moves that corner,
  the middle of an edge of the selected one adds a corner, and Shift+click removes a
  corner while three are left.
- The selected shape (with handles) is taken first, then the smallest. With Ctrl, a new
  one is started, also within another. Dragging with another button pans; the wheel zooms
  as always.
- Drawn, moved and resized coordinates are whole pixels, within the image. One without an
  area is not made.
- Delete or Backspace removes the selected one, arrows move it by a pixel (Shift: 10),
  Escape stops a drag or deselects, Ctrl+Z undoes, Ctrl+Shift+Z or Ctrl+Y redoes.
- The form of a record edits `label`, `color` (an unknown one is shown in the error color
  and not changed) and the numbers of rectangles and points, the fields (a checkbox, a
  dropdown, any number for flags, or a text field, invalid text being marked and not
  changed; a field is changed when left), and removes. A shape without a label is drawn
  with the value of the first field with choices, and colored by it.
- A table without a shape is not drawn on: "Add" in the form of a new record makes a
  record. Where there is one record per key, "Add" is only there while there is none, and
  drawing again changes the record.
- The tab of a batch shows and edits the records of the image shown.
- Without a connection to the session the records can only be looked at.
- Editing goes on while the image is computed again (what is seen is the previous result),
  but needs values for the parameters the table is kept by, as does everything but saving.
  A change made for other values than those of the node by now is dropped.

**What is listed.** A line is what `str()` of the instance of the model says (so `__str__`
of the class decides how it is shown; the worker is asked, `Request::Describe`, and a record
is listed by a summary of its shape and fields until it has answered, or if `str()`
raises, what it raised). An overlay is listed likewise: `str()` of the model instance or
shape which was returned as overlay (`Image.overlays` and overlay nodes: models with a shape
field are overlays by that shape, so a node can return the instances it found).

**Selecting.** Overlays can be selected as records can: by their line, or by a click on the
image. A click takes a record first; clicking again where a record and an overlay overlap
takes the overlay, and again the record. With Ctrl a click makes a new shape, also on an
overlay. Only one thing is selected at a time, an overlay or a record, never both. An
overlay can only be selected and copied, not changed; the "Overlays" checkbox hides them
(and so takes them from the list).
The bar of the tab also has "Annotations" (the records are not drawn on the image or edited
there; the lists and overlays stay) and "Sidebar" (the lists and the form are not shown);
both are per tab and not kept.

**Copying.** Where the selected overlay is of the kind of shape of a table (the chosen one
if it fits, else the first which does), its form has "Copy to Table", which makes a new
record with that shape, without its color, with its label or else the label of new ones,
and the fields of new ones. Nothing else is taken from an overlay, and a table of another
kind gets no button. The overlay stays, and is drawn with the record on top of it; the
copy is selected, to be changed before saving.

**Telling them apart.** On the image and in the list, by what each is:
- overlays: dashed, in their own color; the selected one has a white halo;
- saved records: solid;
- new ones (not saved): solid and filled, `+` before the label (and in the list);
- changed ones: solid and lightly filled, `~`, and dotted where the saved record was;
- removed ones: dotted, crossed out, `×`, still there until the user saves, and listed with
  a line through them (undo brings them back); their form only says so.
Which of these a record is, is `Item::state` of the snapshot (`ItemState`, with `was`, the
saved shape of a changed record).

**Saving.** What the user changes is not kept for others until they save it: the 💾 "Save"
button (Ctrl+S in the image) makes records of all changes of the tables of the node, whatever
values the keys have, "Revert" drops them all. Until then they are kept apart in the database
(see "Storage"), so that they are there again after a restart or a reload. The tab marks
them (`*` in the list) and counts them next to the buttons. Undo and redo are per node and
values of the keys, up to 200 steps, until a reload; they are over what is not saved, and end
with saving or reverting, as the ids of records change. A change which brings a record back to
what is saved is no change. Several UIs show the same changes: they are not per UI.

**Querying.** `query(Table, all=False)` binds an input to the **saved** records: those not
saved are not given to nodes, and what is given changes only when the user saves.
- Without `all`, those of the current values of the keys. The keys are parameters of the
  node using them (it waits for them, and a change runs it again).
- Annotated `list[Model]`; for a batch (`B` in `dims`) `list[list[Model]]`, a list per image up
  to the last one which has any; for `many=False` `Model | None`, the record or none (not for a
  batch, which is a data frame); or `polars.DataFrame`. Anything else, and `all=True` with other
  than a data frame, fails the import. The models are made by calling the class with the fields
  by name, with the shape of the record as the field of the shape.
- The data frame has a column per key (the parameter's name; two keys of the same name make the
  table unusable), `index` for a batch, a **struct** column named after the shape field
  (`x`, `y`, `w`, `h`, `label`, `color` of a rectangle; `x`, `y`, `label`, `color` of a point;
  `points` (a list of pairs), `label`, `color` of a polygon), and a column per other field,
  after those, choices by name. A model without a shape has no struct column. Rows are in the
  order they were made. With `all=True` it gives the records of all values and the keys are no
  parameters of the node.
- It is no data dependency, as for "Queries": the node does not wait for the nodes which edit
  the table, nor gets their result, and 🔄 and 🗑 do not pass the edge. It runs again when what
  it is given changes (also of `cache` and `persist` keys, by a digest of the data), so with `cache=True` every save leaves one more result in memory unless `cache_size` bounds them. Because
  nothing orders them, **a node can edit a table and query it**, and take from nodes which
  query it, without a cycle: it is computed again after each save. A table of metadata is a
  vertex of the graph (`Vertex::Table`): an edge goes from every node which edits it to the table
  (`EdgeKind::Edits`) and from the table to every input which queries it (`EdgeKind::Table`), also
  of the node which edits it. Neither orders anything; both are dashed in the graph view and
  followed by highlighting "Metadata queries".

**Storage.** In the SQLite database of the script (see "Database"), read and written by
Plexure, also for scripts without `persist` nodes. For every table, two tables named
`<script>@metadata@<Class>` and `…@draft`: the first has an `id` (never used again), a
`p:<name>` column per key, `index` (null without a batch), the geometry (`points` as JSON
text), `label` and `color`, and an `f:<name>` column per field; with `many=False` a unique
index over the keys and the image. The second has the same columns, an `id` of its own, and
`replaces` (the id of the record a draft changes or removes) and `deleted`: what the user
changes is a row of it, which is written at once. A record which is not saved has the id
`-id` of its draft in the UI; one which is has its own.
- **Save** is one transaction: it removes what is removed, changes what is changed, adds what
  is new, and empties the drafts; if any of that fails nothing changes and the drafts stay.
  **Revert** empties the drafts.
- No `persist` or `version` is involved: records survive reloads, restarts, version changes
  and "Clear stored results".
- The format of the tables of metadata is kept apart (`plexure_metadata_format`), from that of
  the database (`PRAGMA user_version`), so that changing one does not make the other unusable.
  What each table was made for (columns, keys, `many`, whether it has a shape, whether the
  images are a batch) is in `plexure_metadata`.
- **A table is never changed or thrown away behind the user's back.** If what it was made for
  is not what the model says, because a field, a key, `many`, the shape or whether the images
  are a batch changed (also an added field, also a database of another format of metadata),
  or because a table of that name is there which Plexure did not make, **that table cannot be
  used**: its editors say why in the toolbar and cannot change it, what queries it fails with
  the reason, `plexure metadata` and `annotations` say it; the other tables, results and nodes
  are not affected, and neither are its records and drafts. It is as before when the model is
  as it was. Otherwise `plexure metadata migrate NAME` gives the tables a column for each new
  field (the records have its default; a column which an earlier model of the field left has
  its values again) and leaves in them those of fields which are gone; it refuses any other
  change. `plexure metadata archive NAME` renames the records and drafts to
  `…@archived@<time>` and `…@draft…`, which are kept, and forgets them, so that the model gets
  tables of its own. `plexure metadata` also lists tables of records the file has no model
  for (renamed or removed). The tables of earlier versions (`…@annotations@…`) are not used.

## Plots
A node can return a matplotlib figure, annotated `-> matplotlib.figure.Figure`, or a
plotnine plot, annotated `-> plotnine.ggplot`, or a composition of plotnine plots (`p1 | p2`,
`p1 / p2`), annotated `-> plotnine.composition.Compose` (or `Beside`, `Stack`: shown in the graph
as `plotnine.Compose`). None can be a
parameter. matplotlib and plotnine are optional dependencies (`plexure[plot]`,
`plexure[plotnine]`). plotnine plots are drawn with matplotlib, and everything below holds
for both, "figure" meaning either. Plot compositions (`p1 | p2`) are not supported. As
plotnine itself, a plot of a Polars data frame needs pyarrow.
```python
import matplotlib.pyplot as plt
from matplotlib.figure import Figure
from plexure import node

@node()
def plot() -> Figure:
    fig, axes = plt.subplots()
    axes.plot([1, 3, 2])
    return fig
```
The "Show plot" button opens it in an image tab. Plots are **interactive** by default (see
"Interactive plots"). Otherwise the tab shows a picture, drawn as `savefig` would (by
default as PNG, at twice the figure's dpi), which zooms and pans. Plots have no pixel
tooltip and no "Tooltip" checkbox (see "Images").
Figures inside structured values have their own "Show plot" button.

### Defaults of a node
The `plot` decorator, which like `bind` goes below `node`, says how the plots a node
returns are shown:
```python
@node()
@plot(resolution=(800, 600))  # or: @plot(backend="svg"), @plot(interactive=False)
def curves() -> Figure: ...
```
- `backend` is `"agg"` (default) or `"svg"`.
- `resolution` is `"figure"` (default), `"area"` (the size of the plot area) or a
  `(width, height)` in pixels (50 to 8192), as described below. SVG takes none.
- `interactive=False` shows a picture. Giving `backend` or `resolution`, which describe a
  picture, does so too; with `interactive=True` they are an error.
- All are keyword arguments. Mistakes are reported when the file is imported.

It applies to every figure of the node's result, also those inside structured values, and
to plotnine plots alike. It only sets the defaults: what is chosen in the settings of a
plot's tab wins.

### Plot settings
The bar of a plot's tab chooses how that plot is shown. Changes apply at once. Each plot
tab has its own settings, which are kept (see "Keeping state"). A tab where nothing was
chosen follows the node's `plot` decorator, also after a reload which changes it; the "↺"
button goes back to that.

The bar starts with the "Interactive" checkbox and "↺". For an interactive plot the
navigation follows (see "Interactive plots"), then the menus "Layout" and "Aspect"; for a
picture these choices, and "Fit":

- **Backend**:
  - **Agg** (default): the worker draws pixels.
  - **SVG**: the worker draws an SVG (text as outlines), which Plexure renders itself, at
    the resolution it is viewed at, so it is sharp at any zoom. It has the figure's own
    size. SVGs over 32 MiB (such as of very many points) are refused, saying to use Agg.
- **Resolution** (shown for Agg only):
  - **Figure size** (default): the figure's size at twice its dpi, such as 1280 × 960 for
    matplotlib's default figure.
  - **Plot area**: as many pixels as the tab has for the plot, at the dpi of
    the figure times the scaling of the screen, so that text has its natural size. The
    plot is laid out again, and drawn again when the area is resized. Without this,
    resizing the tab only scales the picture.
  - **Fixed**: a width and height in pixels (50 to 8192), at twice the figure's dpi,
    laid out for that size.

Drawing a picture other than the one made when the node ran happens when a tab asks for it, in the
worker, which takes a moment and waits while a node returning figures is running. It
draws a copy of the figure as the node returned it, so changes made downstream do not show.
A figure that cannot be pickled (such as with a `lambda` as formatter) is drawn from the
object itself instead.

- plotnine plots in dark mode get a dark theme on top of plotnine's current theme (as set
  with `theme_set`), and shapes plotnine would draw black or dark gray by default are
  drawn in light colors. A plot that replaces the theme (such as with `+ theme_bw()`) stays
  as that says; adding to it with `+ theme(...)` keeps it dark otherwise. The same caveats
  as below apply for plots made while the script is imported, or when only a node imports
  plotnine.
- In dark mode the settings of matplotlib's `dark_background` style are applied on top
  of what the script set up; colors a node gives explicitly stay. Matplotlib fixes colors
  when things are created, so switching the theme runs the nodes whose results had figures
  again, and everything downstream of them. Figures created while the script is imported
  keep their colors, and if the script does not import matplotlib itself (only inside a
  node), the first figure drawn may be light.
- Plexure sets matplotlib's backend in the worker (`MPLBACKEND`) to one of its own,
  `module://plexure._backend`: Agg, with timers Plexure runs (see "Interactive plots").
  Once matplotlib is imported the variable says `Agg`, for processes the script starts.
  `plt.show()`
  does nothing there.
- Nodes whose return annotation is or contains a figure type run one at a time, so they
  can use `pyplot`'s global state. Other nodes still run in parallel and should not use
  `pyplot`.
- Drawing a plotnine plot or composition does not change the object, which is passed downstream.
  If it cannot be drawn (such as naming a column that is not there), the node still
  succeeds, with a warning in the output table saying why.
- A returned figure is closed in `pyplot` once drawn, so figures do not pile up. The
  figure object is passed downstream and remains usable (not through `plt.gcf()`).
- A node changing a figure it receives does not change the picture already drawn (it does
  show in interactive plots).

### Interactive plots
Unless the `plot` decorator or the checkbox of its tab says otherwise, a plot is
interactive: the mouse and keyboard go to matplotlib, and the plot is drawn again as it
changes. It works in the native and the web UI, for browser nodes (in the
browser, without the server) as for others (in the server's Python).

- It is drawn by Agg at the pixels of the tab, laid out again when the tab is resized. On
  screens with more than one pixel per point, a drag is drawn at one pixel per point.
- The bar has matplotlib's Home (🏠), Back (⬅), Forward (➡), Pan (✋) and Zoom (🔍) as
  icons which say what they are on hover, and shows what matplotlib says about the pointer,
  such as its coordinates. Nothing is chosen at first, so dragging does nothing but what the
  figure makes of it until Pan or Zoom is.
- Back and Forward step through the views: those of each pan, zoom and rotation, and of
  scrolling, where scrolling without a pause (half a second) is one step. They are disabled
  when there is nothing to go to. Home returns to the first view.
- The wheel (or pinching) zooms around the pointer, in 2D and 3D. A figure with its own
  `scroll_event` callbacks gets those instead; with a key held, matplotlib's own handling
  applies. 3D plots rotate when dragged, while neither "Pan" nor "Zoom" is chosen.
- The figure's own callbacks (`mpl_connect`), picking and widgets work. Key presses go to
  the plot under the pointer. As usual in matplotlib, widgets and animations stop working
  once nothing refers to them, so keep them, e.g. `figure.widgets = slider`. A callback
  which changes the figure asks for it to be drawn with `figure.canvas.draw_idle()`.
- What callbacks print or log is their node's (see "Logging"). A callback which raises
  shows its traceback above the plot until dismissed.
- Animations and timers (`FuncAnimation`, `canvas.new_timer`) run while the tab of the
  plot is in view, as fast as frames are drawn, at most at their interval. `blit=True`
  redraws only what moves, which is much faster. Only timers of canvases made by
  Plexure's backend run: of figures made with `pyplot` (not after
  `matplotlib.use("Agg")`), or of figures already shown interactively.

**Layout and aspect.** The menus "Layout" and "Aspect" in the bar of an interactive plot
override what the code set up, for that tab only (kept with its other settings):
- **Layout**: *as drawn* (default; the figure's own layout engine, if any), *tight* or
  *constrained*. The Layout menu is disabled for plotnine plots, which lay themselves out.
- **Aspect**, of the axes with rectilinear projection (not colour bars): *as drawn*
  (default), *equal* (equal scales, the axes shrinking to a box: `imshow`'s default),
  *equal, filling the area* (equal scales with the data limits extended instead,
  `adjustable="datalim"`; zooming keeps equal scales), or *free* (`aspect="auto"`, the
  axes stretch to the area). When both axes are shared with others, the limits cannot be
  extended and the box shrinks instead. Going back from "filling the area" restores the
  limits as they were when it was chosen.
They are only for interactive plots: pictures (Agg or SVG) show exactly what the code
draws, ignoring the choices without losing them. A change lays the figure out again, as a
new size does; the layout is then kept while navigating. As the figure is the node's own,
the layout engine, the aspects and the positions of the axes are put back after each
request.

**Responsiveness.** One request is made at a time per plot; mouse motions and wheel steps
meanwhile are merged. While panning or zooming with the wheel, the picture of the axes
under the pointer is moved right away and replaced by the real drawing when that arrives
(other axes sharing their limits follow then). Constrained, tight and plotnine's layout is
made for the size of the tab (at the first drawing, when the size or the dpi changes, and
on Home, from the tick labels in view only) and kept while navigating, so that zooming
does not change the size of the panel; while a button is held it is not computed at all. Drawing speed is matplotlib's: simple plots follow the mouse
closely, plots of very many points do not.

**What it works on.** Unlike pictures, which are drawn from a copy, interaction is with the
figure the node returned, since copies lose callbacks and widgets. So:
- downstream nodes have the same figure and see what was done to it, and what they change
  shows up. Its size and dpi are put back after each frame;
- for server nodes all browser tabs (and views) interact with one figure; one sees what
  was done elsewhere once it draws again;
- computing the node again gives a new figure, as it came;
- while a node returning figures runs, interaction waits; in the browser it waits while
  any browser node runs.

plotnine plots are drawn once into a matplotlib figure, which is what is interacted with.

## Plugins

Optional integrations are plugins: crates and Python packages in this repository, built
into the one program (`docs/plugins.md` has the design). The core names none of them.
A plugin has a name (`gstreamer`) and three halves:

- a pure Rust half (`plexure-NAME`, a `plexure_core::Plugin`): the return annotations it
  claims (`Claim`), the text `plexure show` prints for its results (`Plugin::content`,
  `render`, `notes`, `view_label`) and what makes its setters feedback (`feedback`);
- an egui half (feature `ui` of that crate, a `plexure_ui::UiPlugin`) with its tabs
  (`Tab::Plugin { plugin, key }`), panels (`Tab::Panel`, listed in the View menu with
  Runs and Logging), what the outputs list shows of its results and what is kept with the
  file; it is lent a `Host` for what it needs of the app;
- a Python half (`plexure/ext/NAME`, a `plexure._plugin.WorkerPlugin`), which the
  worker imports when a node of the graph is shown with the plugin (`ViewKind::Plugin`,
  from a claimed annotation or `@plexure.view(NAME)`) or a request names it.

`plexure-ext` is the only crate listing plugins and having their cargo features
(`gstreamer`, default); `plexure_ext::register()` hands the pure halves to the core
(called by the CLI, the wasm entry point, the Python module and the session) and
`ui_plugins()` makes the egui halves. What passes between the halves is JSON in one
envelope: `Request::Plugin { id, plugin, what, payload }` answered with
`Event::Plugin { id, content, bytes }` (binary data follows the line), what a plugin
says of a result is `Output::plugin[NAME]`. Over HTTP it is `POST /query` with
`UiQuery::Plugin` (answered with `PluginReply::into_bytes`: the length of the JSON, the
JSON, the data) and, for the workers of all files a session keeps, with
`UiQuery::PluginAll` (`Session::plugin_all`, `PluginAllQuery`). Backends take both in
`Backend::ask` and give the answers through `poll_replies`. Browsers (Pyodide) run no
plugin.

## GStreamer pipelines

It is the plugin `gstreamer` (`plexure-gstreamer`, `plexure/ext/gstreamer`); the user
documentation is the section "GStreamer pipelines" of the guide.

A node can return a [GStreamer](https://gstreamer.freedesktop.org/) pipeline, which
Plexure draws and controls. Video is not played in plexure: sinks such as `autovideosink` open their own windows on
the machine running the script. Single buffers can be looked at (see below). GStreamer and
PyGObject are optional, like matplotlib; they come from nix (`nix/ext/gstreamer.nix`), not
from PyPI.

- A node annotated `-> Gst.Pipeline` returns one. With `@gstreamer.pipeline()` (`from plexure.ext import gstreamer`, below
  `@node()`; it is `@plexure.view("gstreamer")`) it can also return a description, as `gst-launch-1.0` takes it (`-> str`,
  and what is bound to the node gets the description). A description which cannot be
  parsed is a warning, not a failure (what could be built of it is shown, with the findings), and is checked (see "Checks before running"). `view` does not go with `image`, `plot`,
  `browser=True` or a node returning a `Parameter`.
- In the list of outputs a pipeline is a collapsible under the row of its node: its
  header has the play, pause and stop buttons (icons, as in its tab) and the state, and
  under it the elements by their paths, each with its pads (sink pads, then source
  pads) under it. Clicking a pad opens the tab of the buffers there. While the list is
  in view the pipeline is asked about like in a tab, so the state in the header is
  current; nothing is asked of one whose row is not drawn.
  If the question fails, the header shows a warning sign with the error as its tooltip
  and the state "unknown" instead of a spinner; the buttons stay usable and the next
  poll asks again, so it recovers by itself.
- The result has a button opening a tab with the elements and their pads, and the links
  between them, through the ghost pads of bins. Elements inside bins are named
  `bin/element`; bins have no boxes of their own. A link shows what was negotiated, in
  short, and all of the caps on hovering; there are none before the pipeline is paused or
  playing.
- **Properties.** The sidebar lists those of the selected element. The choices of an
  enumeration are read from whatever the installed PyGObject makes of it (a Python enum
  class or the struct `GObject.EnumClass`). A property which cannot be read or
  described is read-only text with the error as its tooltip; the others and the inputs
  still show.
- **Negotiation.** A link without caps says why. Its status is `negotiated` (caps were
  settled on), `pending` or `incompatible`, which comes from asking both pads what they
  can do (`query_caps`, so what the element would accept now, not only its template):
  what the source pad can produce, what the sink pad accepts, and their intersection.
  If that is empty, the fields in which the pair of structures which come closest to
  fitting differ are listed (`format`, `width`, `media type`, `memory` for caps
  features), each with the values of both sides. A link next to the failing one is often
  left with `EMPTY` on one side, because the pad of an element asks what is behind it:
  such links are incompatible but have no conflicts of their own, and the failing link
  is the earliest incompatible one that has (`Pipeline::first_failure`). Failing that,
  it is a link of the element a message says negotiation failed at. The failing link is
  red and thick, the others without caps yellow; they name the fields which differ, or
  say `(none)` once the pipeline has been started and nothing is settled. Clicking such
  a link opens a panel with the fields and, folded, all the caps of both pads and what
  they have in common; clicking it again closes the panel. Links with caps still open
  the buffers.
- **Changes of state which hang.** While the pipeline is changing state, the time it
  has taken is shown (`waiting`). Past 2 s it counts as stuck: the elements which have
  not reached the state, with what they answered to asking for it (`async`: not done,
  `no-preroll`, `failure`), are listed under the bar, each a link selecting the
  element, with the reason where one is known (a sink is ready only once its first
  buffer arrives, so look upstream for what produces none). Those elements are outlined
  yellow in the drawing. Paused or playing, the bar also shows the answer to a latency
  query of the pipeline: whether it is live, and the least and most latency its elements
  add up to (`unlimited` for no maximum).
- **Checks before running.** What is wrong is found without starting the pipeline, and
  shown above the drawing (or, for a description which is no pipeline, below the error)
  as findings: a severity, what is wrong, and what to do about it.
  - *A description which cannot be parsed.* GStreamer stops at its first error, so the
    findings are of that error, and what follows it may be wrong too. What is left is still
    a pipeline to look at: for a link which fails, a property which is wrong and an element
    which is missing, the description is parsed again without it (a link is left out, and a caps
    filter between the two elements with it, a property or an element too), until it parses.
    The tab then shows the elements which could be made, not linked where the link failed, and
    these findings, with the buttons and the graph; only a description with a syntax error, or
    from which nothing is left, is shown as the error alone. Of an element which
    is not there, every one that is missing is named, with the elements of the registry
    it is probably a typo of (the registry is what `gst-inspect-1.0` lists), or, if it
    is the name of a plugin, the elements that plugin has. There is no list of which
    package has what: if nothing in the registry is near, it says that no installed
    plugin has it. Of a property which is not there: the properties it is probably a typo of, or all of
    them. Of a value which is refused: what it takes (choices, a range, `true` or `false`).
    Of a link which fails: the fields of the caps of both sides which differ, also if what
    is wrong is a caps filter between them, and what may be missing (`videoconvert` or
    `videoscale` between raw video, `audioconvert` or `audioresample` between raw
    audio, a decoder or encoder between media types). Two caps filters in a row (which
    GStreamer reads as an element named `video`) are told as that. The elements are
    found by reading the description, so these hints can miss in odd cases.
  - *A pipeline.* Pads which are always there and are linked to nothing are warned of
    (a sink pad nothing feeds, a source pad which goes nowhere), with the element they
    belong to; pads made on request or later are no fault. Those of a pipeline made in
    Python are what shows a `link()` which returned `False`.
- Play, Pause and Stop (icons; the NULL state) change its state. The bar says the state, the
  position in the stream and its duration; what the bus says is listed below.
- **Messages.** Errors, warnings, information and the end of the stream are kept (the
  last 200 of a play; pressing Play clears them), oldest first, each with the time since
  the pipeline was first looked at, the element (and pad) it comes from, its text and the
  debug text of the element (under it, in grey). Of errors the domain and code of the
  `GError` are kept too, and the name of the code (`state-change`, `format`, `failed`),
  as is whether it says that negotiation failed (a stream error of the format, or
  `not-negotiated` in its debug text). The source is a link which selects the element,
  and the box of an element with a warning or an error is outlined yellow or red. With an
  element selected, "of the selected element" lists only its messages (and those of the
  elements inside it, if it is a bin). Messages are read on a thread of their own,
  whether a UI looks or not; a message which cannot be read is told as an error rather
  than stopping that.
- Clicking an element lists its pads and its properties. Of each pad, it says what the
  template promised (`ANY` or a list of formats), what the pad answers to a caps query
  now (which follows the properties of the element and what is linked to it, and is
  marked "narrower than its template" if it differs), what was negotiated, and what it
  is linked to. "Pad templates" lists those of the factory with how many pads each has:
  pads which `decodebin` or `tee` make later (`sometimes`, `request`) are not there
  until they are, which is why an element can lack one; those not there yet are
  yellow.
- Clicking an element also lists its properties. Writable ones
  of types which can be written as text can be changed, also while playing (whether that
  has an effect is up to the element). A value which is not one is refused. `name` cannot
  be changed.
- The tabs of a file's pipelines and pads are kept with the file, like those of tables:
  switching to another file and back (or restarting) opens them again, with the
  element or link which was selected, and a pad live. The pipelines themselves go on in
  the worker of their session meanwhile.
- The pipeline stays in the Python worker. When the node is computed again, the previous
  pipeline is stopped and the new one is put into the state last chosen for it, so that
  changing a parameter keeps it playing; properties set in the UI are lost. Only the
  newest pipeline of a node runs (of cached results, the others are stopped). Reloading
  starts with stopped pipelines.
- A tab in view asks about its pipeline twice a second while it plays, once a second
  else. Hidden tabs ask nothing; the pipeline goes on.
- Plexure reads the bus of the pipelines, so user code cannot rely on getting messages
  from it. Callbacks which need a GLib main loop are not called.

### The Pipelines panel

One of the panels of the View menu (hidden at first, with Runs and Logging when shown).
It lists the pipelines of **all files** the session keeps, not only of the one shown:
a session keeps the worker of every file it showed, so their pipelines go on while
another file is shown. Per pipeline: the file, the node, its state (and the one it is
changing to), how many elements it has, how many errors and warnings its bus said, and
the play, pause and stop buttons, which work for the pipelines of the files which are not
shown too. The node of a pipeline of the shown file opens its tab; for another file the
file has to be shown first. While the panel is drawn it asks every second (twice a second
while something plays), once for all workers (`UiQuery::PluginAll`, `Session::plugin_all`);
nothing is asked while it is hidden. A file whose worker has gone is not listed.

### From the command line

`plexure show NODE` of a node returning a pipeline prints it as text, for agents and
logs: its state, the checks (see above), where negotiation fails first (the caps the
source pad can produce and the sink pad accepts, the fields which differ and what may
help: `videoconvert`, `videoscale` and so on), its links with what was negotiated
(`NO COMMON CAPS` for the failing one), and what the bus said, with the debug text.
For a description which cannot be parsed it prints the findings. `-o element=PATH` adds the
pads (with what they answer and, if that differs, the template), the pad templates and the
properties of an element. `-o play=SECONDS` plays the pipeline first
until it plays, is stuck or has an error, then stops it again, so that what only
runtime negotiation shows can be seen. `--json` has the same as data.

### Looking at what passes a pad

Clicking the caps of a link, or "View" at a pad of the selected element (any pad, so
also those of sinks), opens a tab for it, named `node · element.pad`, which shows the
buffers there. It is meant for inspecting, not for watching. Only the node's pipeline
is looked at, in the worker.

- **Picture.** Buffers of `video/x-raw` in system memory are shown as images, with the
  zoom, panning and the exact values under the pointer of any image. Gray (`GRAY8`,
  `GRAY16`) is kept as it is, formats with alpha become RGBA and the rest RGB, converted
  by GStreamer (so values of YUV are those of the RGB they convert to). Raw video in
  other memory (`memory:GLMemory`, `memory:DMABuf` and so on), audio and encoded
  streams have no picture, which the tab says, but have metadata.
- **Live and frozen.** Live, the picture is scaled down to the size of the tab (in steps
  of 64 pixels) and asked for again and again, at the rate chosen (1, 5, 15 or 30 a
  second; 15 at first), one question at a time, so a slow connection gets fewer frames.
  The values of a scaled picture are not shown. "Freeze" asks for the buffer which was
  shown, at full size and once, after which nothing is asked until "Live".
- **Nothing is sent for what is not in view.** The tab asks only while it is drawn: not
  hidden behind another tab, and not while the window is minimized or covered. The
  worker answers questions only, and takes its pad probe off after five seconds without
  one.
- **Not in the way.** A probe on the pad copies one buffer when asked, if it is a
  picture. What the pipeline and scripts do with buffers is not touched, and no
  buffer is held (except that copy). Paused, a sink shows what it last rendered
  (`last-sample`), if it has that; other pads show the last buffer looked at, and else
  say that nothing has passed since the tab began to look.
- **Metadata.** Of the buffer: PTS, DTS, duration, running time, offsets, flags, size
  and memory types; of its stream: the stream id, the segment and tags; the caps; and
  every `GstMeta` on the buffer, with the fields read of those which are known
  (`GstVideoMeta`, crop, regions of interest, reference timestamps, time codes and meta
  registered by name, whose structure is shown) and the name of the others. They come
  with the buffer, so also if it has no picture. They are shown on an opaque panel
  over the right edge of the picture (where the pixel tooltip does not show), so that showing or hiding it ("Hide info", kept
  per tab) does not resize the picture; without a picture they are the contents of the
  tab. The bindings cannot list metadata
  (`Buffer.foreach_meta` crashes the interpreter), so `plexure/ext/gstreamer/_gstmeta.py` reads them with
  `ctypes` through the C library, which depends on its structures. A test checks them
  for the version in nix.
- The picture travels as bytes after the JSON line, like those of interactive plots,
  and in `POST /query` as the data of a `PluginReply`, uncompressed. Over
  loopback the worker and server answer in about 35 ms up to 1080p and 50 ms at 4K (the
  wait for the next buffer is most of it), and a frozen 4K picture of 25 MB in 130 ms.

Not there (yet): showing video as it plays, boxes for bins, pad properties, seeking, dot
dumps, pipelines inside structured values, control of pipelines from the command line
(`plexure show` only prints them), buffers in other memory types, and
analytics metadata (shown by name only).

## ImGui views

A node annotated to return `ImGui(draw, fps=None)` (`from plexure.ext.imgui import ImGui`) is a view drawn with
[Dear ImGui Bundle](https://github.com/pthom/imgui_bundle), which is optional like
matplotlib (`plexure[imgui]`, with numpy, which it needs here). It has the button and
tab of a plot (📈), without plot settings. `draw()` makes the widgets of one frame with
`imgui`, `implot`, `immvision` and so on, in a window filling the tab. No application
is run.

The whole integration is the plugin `imgui` (`plexure-imgui`, `plexure/ext/imgui`), whose
cargo feature `imgui` of `plexure-ext` (and so of `plexure-py`, `plexure-cli` and
`plexure-web`) is on by default. Without it a node annotated `ImGui` is an ordinary
node whose value is not shown ("unsupported data type"), and the graph, engine and
protocol know nothing of views. The Python files stay, as they are imported only when a
view is drawn.

It uses what a plugin may do with interactive plots: the plugin claims its annotation
with `Claim::plot` (so the node has the button and tab of a plot, `ViewKind::Plot`),
`ImageInfo::source` names the plugin which draws the frames, a frame has `Frame::drawn`
(the plugin's JSON, and how many bytes of draw data come along instead of pixels), the UI
holds a `FrameDrawing` the plugin made (`UiPlugin::drawing`), which tells what it holds
with the next request (`InteractQuery::held`: the textures) and paints what it received;
`Plugin::feedback` makes the setters of such nodes `EdgeKind::Feedback`.

- `draw` is called in the worker whenever the user does something with the view, and
  with `fps` that often while the tab is open. The worker sends what Dear ImGui wants
  drawn (triangles and textures), which the UI paints with egui, so independent of its
  renderer.
- Nodes are to be stateless: a run replaces `draw`. What Dear ImGui itself keeps (the
  layout, which headers are open, which widget is held) is kept per node across runs,
  until a reload.
- Inputs bound with `setter` work in `draw`, while events of the user are handled. Unlike
  other nodes, **a view may set parameters upstream of it**, so that a widget can show
  the value it sets. Such a setter orders nothing (`EdgeKind::Feedback`).
- What `draw` raises is shown above the view, which goes on.
- What uploads OpenGL textures of its own, such as ImmVision, needs a context without
  a window: EGL's surfaceless platform with the system's `libEGL`, `libGL` and driver
  (Linux). Without it the widgets which need it (ImmVision's `image`, `image_display`,
  `image_display_resizable`, `inspector_add_image` and `inspector_show`) raise, and the
  others work.

Not there (yet): browser nodes, views inside structured values, `plexure show` of a
view, mouse cursor shapes, the clipboard, and modifier keys other than Ctrl.

## Selecting from results

Where a parameter node *defines* a parameter, a node can also let the user *set* parameters
by selecting something in its result: with `select` for what Plexure knows how to select
from (data frames), and with a `setter` for everything else (such as matplotlib figures).
Tables of stored results can be selected in without either.

```python
import matplotlib.pyplot as plt
import polars as pl
from matplotlib.figure import Figure
from plexure import Parameter, SetValue, bind, node, select, setter

sample = Parameter[int]("sample")

@node()
@select(id=sample)                       # column=parameter
def overview() -> pl.DataFrame: ...

@node()
@bind(frame=overview, choose=setter(sample))
def scatter(frame: pl.DataFrame, choose: SetValue[int]) -> Figure:
    fig, ax = plt.subplots()
    ax.scatter(frame["x"], frame["y"], picker=True)
    fig.canvas.mpl_connect("pick_event", lambda e: choose(frame["id"][int(e.ind[0])]))
    return fig

@node()
@bind(which=sample)
def details(which: int) -> str: ...
```

### Targets
What can be set is an explicit parameter or a parameter defined by a node (given as that
node). Selecting **enters a value**, as if typed: it ends following the default, limits and
choices apply (a value not allowed is marked invalid), and it can be edited by hand. For a
defined parameter whose node has no current result, it is checked once that returns. A
parameter can be set by several nodes and by hand; the last one wins. Values set this way
are kept like any other (see "Keeping state").

**Setting is not a data dependency.** It does not make the parameter one of the node's, nor
count for caching, persistence, 🔄, 🗑 or highlighting. The graph view draws an edge from the
node to the parameter, distinct from the others.

A node cannot set (with `select` or `setter`) a parameter which is upstream of it, as selecting would then compute
anew what was selected in. This counts all edges, those of setting among them: node A
cannot set `p` and use `q` while node B uses `p` and sets `q`. Restoring from stored results
is exempt (see "Tables of stored results"), and so are the setters of nodes returning
`ImGui` (see "ImGui views").

### `select`: rows of data frames
`select` goes below `node`, like `bind`, and maps columns to parameters. Names which are
not identifiers are given as `**{"my column": parameter}`. Several can be stacked, with
each column and each parameter at most once per node.

- It applies to a returned data frame and, like `image` and `plot`, to every data frame
  inside a returned structured value. The result is passed downstream unchanged.
- **Clicking a row** of the table selects it and sets all mapped parameters from that row,
  together, so that nodes downstream run once. Hidden columns count too. A null leaves its
  parameter as it is. Clicking the selected row again does nothing.
- A cell holds the value itself; for an enum or flag, its name as a string.
- **At most one row is highlighted**: the one selected, while all mapped parameters still
  have its values. Setting any of them otherwise (by hand or elsewhere) removes the
  highlight; no other row is highlighted for matching them. Sorting keeps the highlight on
  the row. After the node is computed again, it is on the first row, in the original order,
  with the same values in the mapped columns, if there is one. The selected row is shared
  by all browser tabs and kept like the values.
- **Deselecting**: the bar of the table's tab has an icon button, "Unselect" (✖), enabled
  while a row is highlighted. It ends the highlight; the parameters keep their values.
- A returned data frame lacking a mapped column, or with one of a type which does not fit
  the parameter, cannot be selected in, and the node gets a warning saying why. Such data
  frames inside structured values are just not selectable.

On a `persist` node returning `float`, `int`, `bool` or `str`, which has no data frame to select
in, `select` applies to its table of stored results instead (see below).

### Tables of stored results
Every table of stored results (see "Stored results as a table") is selectable, without
anything in Python (but for one of a node with neither parameters upstream nor `select`,
where there is nothing to set). Its parameter columns are the parameters upstream of the node, so
**clicking a row restores them**: explicit, implicit and defined ones, all together. The
node then shows the stored result without computing it. Although these are upstream of the
node, this is allowed: the table only changes when results are written or cleared. The graph
view draws no edges for it, and it does not count in the rule under "Targets".

`select` on the node *adds* parameters set by the same click:
```python
rate = Parameter[float]("rate")
baseline = Parameter[float]("baseline")

@node(persist=True, version="1")
@bind(r=rate)
@select(rate=baseline)       # column of the stored table = parameter
def experiment(r: float, steps: int = 100) -> float: ...
```
Clicking a row sets `rate` and `experiment.steps` to those of the row, and also `baseline`
to its `rate`.

- Columns are named as the table shows them, so `result` can be mapped too. These targets
  follow the rules under "Targets", the upstream one included.
- For a column that is not there or does not fit its target, the node gets a warning, and
  clicking only restores.
- Values are those in the database, not the text shown. They are set as usual, so one which
  is no longer allowed (such as a removed choice) is marked invalid. A defined parameter
  whose node depends on restored values is checked after that node ran with them.
- A row computed with other versions upstream than the current ones, or from queried data
  which has since changed, restores the same way. Its result is then computed anew and
  becomes another row; a tooltip on such a row says so beforehand.
- Highlighting and "Unselect" work as for data frames, the parameters being all those a
  click sets. The highlighted row is recognized by everything the result is stored by, so
  not mistaken for one differing only in versions or queried data.

To select among other rows or columns than the table's, or to set only other parameters
without restoring, bind a node to `query` of it and use `select` there.

### `setter`: selecting in your own code
`@bind(choose=setter(parameter))` gives the input a function which sets the parameter. The
node connects it to whatever the user does: picking, mouse and key events, widgets.

- `choose(value)` takes a value of the parameter's type (an `int` is fine for a `float`, as
  are numpy's scalars) or `None`, which changes nothing. Another type raises.
- It is **only for user interaction**: it works while a user's event is handled. It raises
  while the node is computed, and from timers, animations and other threads.
- Several parameters take several setters. What is set while handling one event is applied
  together.
- A callback which raises shows its traceback above the plot (see "Interactive plots").
- Highlighting what was selected is up to the node: changing the figure in the callback and
  calling `draw_idle()` lasts until the node is computed again.
- Calling the function of the node directly, any callable can be passed.

### Restrictions
These fail the import of the file:
- a target which is neither an explicit parameter nor a node defining one, or which is
  upstream of the node (see "Targets");
- `select` on a node whose return annotation is neither a data frame nor a structured
  value, unless it is a `persist` node returning `float`, `int`, `bool` or `str`;
- `select` or `setter` on a browser node, or a browser node which a plugin shows (a
  return annotation a plugin claims, such as `plexure.ext.imgui.ImGui`, or `view`):
  browsers run no plugins;
- `setter` on a `persist` node (callbacks cannot be stored; `cache` is fine, and `persist` is fine
  with `select`);
- `setter` together with a `plot` decorator which makes the plots pictures. With
  "Interactive" switched off in a plot's tab, nothing can be selected in it.

There is no selecting of several rows or points at once.
