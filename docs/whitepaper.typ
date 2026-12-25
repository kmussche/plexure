// Plexure graph model. Build with `just pdf`.
#set document(title: "Plexure graph model")
#set page(paper: "a4", margin: (x: 2cm, top: 1.8cm, bottom: 1.6cm), numbering: "1")
#set text(size: 9.5pt)
#set par(justify: true, leading: 0.55em, spacing: 0.75em)
#set heading(numbering: "1.")
#show heading: set block(above: 1.1em, below: 0.55em)
#show heading.where(level: 1): set text(size: 11pt)
#show heading.where(level: 2): set text(size: 10pt)
#show raw.where(block: true): set text(size: 7.8pt)
#show raw.where(block: true): block.with(fill: luma(246), inset: 6pt, radius: 2pt, width: 100%)
#show figure.caption: set text(size: 8.5pt)
#show figure: set block(spacing: 1em)

// A small drawing kit for the example graph: coordinates in cm.
#let u = 1cm
#let bw = 2.1
#let bh = 0.8
#let vertex(x, y, name, sub: none, param: false, dim: false) = place(dx: x * u, dy: y * u, box(
  width: bw * u, height: bh * u, radius: if param { bh / 2 * u } else { 2pt },
  stroke: 0.6pt + if dim { luma(150) } else { black },
  fill: if param { luma(235) } else { white },
  align(center + horizon, text(size: 8pt, fill: if dim { luma(120) } else { black })[
    #name#if sub != none [ \ #text(size: 6.5pt, style: "italic", sub)]
  ]),
))
#let arrow(x1, y1, x2, y2, dash: none, paint: black, thickness: 0.7pt) = {
  let (dx, dy) = (x2 - x1, y2 - y1)
  let l = calc.sqrt(dx * dx + dy * dy)
  let (ux, uy) = (dx / l, dy / l)
  let (hx, hy) = (x2 - 0.2 * ux, y2 - 0.2 * uy)
  place(line(start: (x1 * u, y1 * u), end: (hx * u, hy * u),
    stroke: (paint: paint, thickness: thickness, dash: dash)))
  place(polygon(fill: paint, stroke: none, (x2 * u, y2 * u),
    ((hx - 0.08 * uy) * u, (hy + 0.08 * ux) * u), ((hx + 0.08 * uy) * u, (hy - 0.08 * ux) * u)))
}
// From the right side of the box at (x1, y1) to the left side of the one at (x2, y2).
#let link(x1, y1, x2, y2, ..style) = arrow(x1 + bw, y1 + bh / 2, x2, y2 + bh / 2, ..style)
#let yes = sym.checkmark
#let no = [–]

#align(center)[
  #text(size: 15pt, weight: "bold")[Plexure graph model] \
  #v(0.2em)
  #text(size: 9pt)[Background for developers. Where this note and the code differ, the code is right; the table at the end says where to look.]
]

#block(inset: (x: 1.2cm))[
  #set text(size: 9pt)
  *Abstract.* Plexure turns a Python script into a graph of functions whose inputs are bound to other functions or to parameters that the user edits. This note describes the model behind it: a directed graph with typed edges (§3); parameters that name every result by the values it depends on, which gives caching, invalidation and storage from one definition (§4); inputs that choose their source at run time without changing the shape of the graph (§5); and a scheduler that computes only what is both affected and wanted, while all feedback goes through the user from one evaluation to the next (§6), also under several assignments at once, which share every result they agree on (§6.1). §7 relates the model to build systems and incremental computation. It assumes familiarity with graphs and basic programming-language semantics, and nothing about Plexure.
]

#{
  show outline.entry: set block(spacing: 0.45em)
  set text(size: 9pt)
  outline(title: text(size: 11pt)[Contents], depth: 1)
}

= Why a graph model

An analysis script is mostly a chain of functions: load data, clean it, fit a model, plot. While exploring, a user changes one setting at a time and looks again. Whether that feels instant or slow depends on three questions:

+ *What must be computed again?* Only what the change can affect.
+ *What can be reused?* Any result computed before from the same inputs, kept in memory or on disk, also from an earlier session.
+ *In what order?* A function must run after what it takes from, and nothing should wait needlessly.

Plexure answers all three from one structure. The answer to the first two is a _key_ per result: the function, plus the values of exactly the parameters it depends on. The answer to the third is a topological order of the graph. The note makes this precise and then adds what an explorer also wants: to switch between alternative inputs at run time without spoiling either answer.

= A running example

#figure(
  ```python
  threshold = Parameter[float]("threshold", min=0.0, max=1.0, default=0.5)
  method = Parameter[Literal["quick", "exact"]]("method")

  @node()
  def load(path: Path) -> pl.DataFrame: ...                     # `path` is left unbound

  @node()
  @bind(data=load, cut=threshold)
  def clean(data: pl.DataFrame, cut: float) -> pl.DataFrame: ...

  @node()
  @bind(data=clean)
  def quick(data: pl.DataFrame, order: int = 1) -> float: ...

  @node()
  @bind(data=clean)
  def exact(data: pl.DataFrame, tol: float = 1e-6) -> float: ...

  @node(persist=True, version="1")
  @bind(score=conditional({"quick": quick, "exact": exact}, method))
  def report(score: float) -> float: ...
  ```,
  caption: [The running example (imports omitted).],
  kind: raw,
) <code>

`@node()` makes a function a node of the graph. `@bind` connects an input to a node, whose result is passed in, or to an explicit `Parameter`, whose value is. An input left unbound, such as `path` of `load` or `order` of `quick`, is an _implicit parameter_ of its node, written `load.path`. The user edits all parameters in the UI. The input `score` of `report` comes from `quick` or from `exact`, depending on `method`. @graph shows the graph that Plexure builds from @code while `method` is `"quick"`.

#figure(
  box(width: 15.2cm, height: 3.6cm, {
    vertex(0, 0.2, [load], sub: [path])
    vertex(0, 1.9, [threshold], param: true)
    vertex(3.2, 1.05, [clean])
    vertex(6.4, 0.0, [quick], sub: [order])
    vertex(6.4, 1.3, [exact], sub: [tol], dim: true)
    vertex(6.4, 2.65, [method], param: true)
    vertex(9.6, 1.3, [report])
    link(0, 0.2, 3.2, 1.05)
    link(0, 1.9, 3.2, 1.05, paint: luma(120), thickness: 0.5pt)
    link(3.2, 1.05, 6.4, 0.0)
    link(3.2, 1.05, 6.4, 1.3)
    link(6.4, 0.0, 9.6, 1.3)
    link(6.4, 1.3, 9.6, 1.3, dash: "dashed", paint: luma(120))
    link(6.4, 2.65, 9.6, 1.3, dash: "dotted")
    // Legend.
    let legend(y, name, ..style) = {
      arrow(12.4, y, 13.3, y, ..style)
      place(dx: 13.45 * u, dy: (y - 0.17) * u, text(size: 7.5pt, name))
    }
    legend(0.4, [Data])
    legend(0.95, [Argument], paint: luma(120), thickness: 0.5pt)
    legend(1.5, [Condition], dash: "dotted")
    legend(2.05, [Branch], dash: "dashed", paint: luma(120))
  }),
  caption: [The example for $σ("method") = "quick"$. Rectangles are nodes, with their implicit parameters in italics; rounded boxes are explicit parameters. `exact` is inactive (§5). With `method` set to `"exact"`, the two edges into `report` from `quick` and `exact` swap kinds, and nothing else changes.],
) <graph>

= The typed graph

*Vertices and edges.* Let $N$ be the set of nodes, $P$ the set of explicit parameters and $M$ the set of tables of metadata (§6); the vertices are $V = N ⊎ P ⊎ M$. Implicit parameters are not vertices: they belong to their node, and no edge touches them. Nor are the results that a `persist` node keeps in the database: they are a row of its box, from which Query edges start in the drawing. Every relation between vertices, whatever declares it, is an edge with a _kind_ from a finite set $K$, so the graph is $G = (V, E)$ with $E ⊆ V × K × V$, a multigraph. What a kind means is fixed by three predicates, given in @kinds; the rest of the code asks these predicates and never looks at kinds directly:

- $"ord"(k)$: the edge _orders_: its source comes before its target, in scheduling and in the drawing.
- $"res"(k)$: the edge _carries a result_: the target waits until the source has been computed.
- $"pass"(k) ∈ {"all", "self", "none", "subst"}$: which parameters of the source affect the target (§4).

#figure(
  table(columns: (auto, auto, auto, auto, auto, auto, 1fr), stroke: 0.4pt + luma(160), inset: 3.5pt, align: (left, left, left, center, center, center, left),
    table.header([*Kind*], [*Declared by*], [*From → to*], [*ord*], [*res*], [*pass*], [*Meaning*]),
    [Data], [`@bind(x=node)`], [node → node], yes, yes, [all], [`x` is given the node's result.],
    [Override], [`override(node, p=v)`], [node → node], yes, yes, [subst], [`x` is given the node's result as if `p` were `v` (§4, §6.1).],
    [Decision], [`conditional(…, node)`], [node → node], yes, yes, [all], [The node's result chooses a source for `x` (§5); it is waited for but not given.],
    [Argument], [`@bind(x=param)`], [param → node], yes, no, [self], [`x` is given the parameter's value.],
    [Condition], [`conditional(…, param)`], [param → node], yes, no, [self], [The parameter's value chooses a source for `x` (§5).],
    [Branch], [a source not chosen], [any → node], yes, no, [none], [Keeps order and layout while not in use (§5).],
    [Query], [`query(node)`], [node → node], yes, no, [none#super[†]], [`x` is given the stored results of a `persist` node.],
    [Table], [`query(Table)`], [table → node], no, no, [none#super[†]], [`x` is given the saved records of the table.],
    [Edits], [`@image(annotate=Table)`], [node → table], no, no, [none], [The node shows the table's records and the user edits them there.],
    [Definition], [`-> Parameter[T]`], [node → param], yes, no, [none], [The node computes the parameter's limits and default.],
    [Setter], [`setter(param)`], [node → param], yes, no, [none], [The node may set the parameter while handling a user event.],
    [Feedback], [setter of a view], [node → param], no, no, [none], [The same, for an interactive view, where it may be upstream (§6).],
    [Select], [`@select(col=param)`], [node → param], yes, no, [none], [Clicking a row of the result sets the parameter.],
    [DisplayData], [`@image(overlay=node)`], [node → node], yes, no, [none], [The source's result is shown with the target's, for its view only (shapes on images). The target's view type decides the payload (§3).],
  ),
  caption: [Edge kinds. #super[†]What these read is data in the database rather than parameter values; it enters the key as a digest (§4).],
) <kinds>

*Computational and presentational kinds.* The kinds fall in two classes. The _computational_ kinds (Data, Override, Decision, Argument, Condition, Query, Table, Definition; Edits has no effect on a result) decide what a result is: they are the ones with $"pass" ≠ "none"$, together with the stored data that enters the key as a digest. The _presentational_ kinds (DisplayData, Select, Setter, Feedback, and Branch while a source is not chosen) decide how a result is shown or what the user can do with it, and never change a key: DisplayData adds a second result to the target's view, and Select, Setter and Feedback let the view write back to parameters. They exist for ordering, layout and the UI, which is why they pass nothing. Keeping them apart means a new way of showing results needs a new payload for DisplayData, not a new rule for keys.

*Acyclicity.* Let $G_"ord"$ be $G$ restricted to the edges whose kind orders. The central invariant is that _$G_"ord"$ is a DAG_. For most edges this holds by construction: a node can only be bound to nodes and parameters that already exist, so the edge points from an older vertex to a newer one. The exceptions are the edges from a node to a parameter (Definition, Setter, Select): the parameter may be older than the node, even upstream of it, and a node that sets a parameter it depends on is a cycle. So every addition is checked in full. A node is added with its new parameters all or nothing, and only if the graph still builds: the builder refuses a node that sets a parameter upstream of itself, and it sorts $G_"ord"$ topologically. The built graph is immutable and carries an index: the edges by either end, the topological order, and the parameter sets $Θ$ of §4. A graph received from a worker process is checked in the same way.

*Three kinds that do not order.* Feedback, Table and Edits are outside $"ord"$ on purpose, because what they express is circular. An interactive view may show a parameter and let the user drag it, although the view depends on that parameter. A node may edit a table of annotations that it also reads. Neither is a dependency within one evaluation: both take effect in the next one (§6).

= Parameters, keys and the symbolic reading

*Parameters.* The parameters are the explicit ones and the unbound inputs:
$ Π = P ⊎ {(n, i) : n ∈ N, i "an input of" n "without binding"}. $
Each $π ∈ Π$ has a type $τ(π)$, limits $λ(π)$ (a range, a length or a set of choices), a default, and possibly a value entered by the user. An _assignment_ $σ : Π ⇀ "Val"$ gives each parameter its entered value, or else its default, with $σ(π) ∈ λ(π)$. A parameter without either has no value yet. A node annotated `-> Parameter[T]` _defines_ a parameter (a Definition edge): when it runs, it supplies $λ$ and the default, for instance a slider's range taken from the data. It does not supply the value, so it is not a data dependency.

*Parameter sets.* For each vertex $v$, the set $Θ(v) ⊆ Π$ holds the parameters that its result depends on:
$ Θ(v) = "own"(v) ∪ ⋃_((u, k, v) ∈ E) "pass"_k (u), quad "pass"_k (u) = cases(Θ(u) &"if pass"(k) = "all", {u} &"if pass"(k) = "self", ∅ &"if pass"(k) = "none") $
(the case $"pass"(k) = "subst"$ follows below). Here $"own"(π) = {π}$, and $"own"(n)$ holds the implicit parameters of $n$ plus two that no edge shows: the key parameters of an annotation table that $n$ reads, and an input that chooses its own source (§5), which is itself a parameter. The recursion is well founded because every kind with $"pass" ≠ "none"$ orders, so $Θ$ is computed once, in topological order, and kept in the index. In the example:
$ Θ("load") &= {"load.path"}, & Θ("clean") &= Θ("load") ∪ {"threshold"}, \
  Θ("quick") &= Θ("clean") ∪ {"quick.order"}, quad & Θ("report") &= Θ("quick") ∪ {"method"}. $

*The symbolic reading.* Read each parameter as a symbol. Then the result of node $n$ is a term $r_n$ over the symbols $Θ(n)$, the whole graph is a family of terms with shared symbols, and evaluation under $σ$ substitutes values for symbols. If the functions are deterministic, $r_n$ is determined by $σ|_(Θ(n))$ together with the data $D(n)$ that $n$ reads: from the database through Query and Table edges, and from the files which parameters of paths in $Θ(n)$ name (of these, the time of the last write and the size). Files which a function names itself, by calling `track_file` as it runs, are known only after the run. They are not in the key; the result carries them, with those of the results it was computed from, and a result found by its key is used only if they are unchanged. (With `watch=False` a change starts no evaluation, and results already shown are marked as outdated.) A node declared `pure=False` is outside this assumption. The _key_ of a result is therefore
$ "key"(n, σ) = (n, thick σ|_(Θ(n)), thick h(D(n))) $
with $h$ a digest. Most of Plexure's behaviour follows from this one definition:

+ *Invalidation is exact.* Changing $σ(π)$ changes the key of exactly the nodes with $π ∈ Θ(n)$; all others keep their results, however close they are in the graph. In the example, changing `quick.order` leaves `clean` alone. Old results are not destroyed, only no longer looked up: going back to a previous value finds them again.
+ *Caching is lookup by key.* `cache=True` keeps results in memory under their keys. `persist=True` stores them in SQLite as rows of a relation with one column per element of $Θ(n)$, a column per digest in $D(n)$, and the result. Such a table is the function $r_n$, sampled at the points the user has visited.
+ *Stored rows can be inverted.* The columns of a stored row are exactly $Θ(n)$, so clicking a row restores $σ$ on $Θ(n)$: it returns to the point where that result was computed. A live data frame has no such columns. There, `@select(col=param)` declares a mapping from columns to parameters (Select edges), and clicking a row sets the parameters through it.
+ *The UI shows the symbols.* A parameter widget is a free symbol, an output not yet computed is a term not yet evaluated, and a greyed widget is a symbol that no term in use contains (§5).

*Tracking by value.* The key above tells results apart by how they came about, not by what they are: two values of a parameter of $u$ give two keys to everything downstream, even where $r_u$ is the same for both. For a node declared `tracked_by="value"` the key goes by the result instead. Let $V ⊆ N$ be these nodes. In the keys downstream, each $u ∈ V$ is a cut: the walk upstream from $n$ stops there, so that $Θ(n)$ and $D(n)$ are restricted to what reaches $n$ on a path avoiding $V$, and a digest $h(r_u (σ))$ is added for every $u ∈ V$ that is met. In symbols, the term $r_u$ is replaced by a constant, its value. This is sound for the same reason as before, since $n$ sees $u$ only through that value, and it finds more. The price is that the key is no longer known from $σ$ alone: $u$ has to be evaluated, or found, before anything downstream can be looked up. This is early cut-off as build systems have it, chosen per node. Invalidation still follows the full $Θ$, and a stored row no longer determines the parameters behind the cut.

*Overrides as substitution on one edge.* An Override edge $(u, "Override", n)$ carries a partial assignment $ρ : Π ⇀ "Val"$ written in the code, as in `@bind(exact=override(solve, method="exact"))`. In the symbolic reading it gives $n$ not the term $r_u$ but $r_u [ρ]$, the term with the symbols of $"dom" ρ$ replaced by constants, so through it
$ "pass"_"Override" (u) = Θ^ρ (u) ∖ "dom" ρ, $
where $Θ^ρ$ is the parameter set computed with the values of $ρ$ fixed: a conditional upstream of $u$ whose condition $ρ$ sets takes the branch that value chooses, whatever $σ$ says, so $Θ^ρ (u)$ may contain parameters of a branch not chosen under $σ$. Substitutions compose along a path, the one nearer to $u$ winning. Since $ρ$ is fixed by the graph, it is part of $n$'s definition, like its code, and enters the fingerprint but not the key. The parameter set stays exact only if $ρ$ cannot change anything $Θ$ does not see, so the builder refuses $ρ(π)$ where $π$ affects a deciding node, a node defining a parameter or the key of a table upstream of $u$, and values outside $λ(π)$. A node may take $u$ both ways: in `compare`, $Θ$ has `method` through the Data edge of `fast` and not through `exact`.

The key depends on $σ$ only through $σ|_(Θ(n))$. This is what lets the engine evaluate the graph under several assignments at once and compute each result only once (§6.1).

*What the key assumes.* The key is sound only if $r_n$ really is a function of what the key names. Plexure cannot check this: a node that reads a file it does not name, or that draws unseeded random numbers, breaks the assumption. Code is not part of the key either. In memory, a result is carried into the new worker of a reload only if the version of the code of its node, and of every node upstream, and the wiring between them are unchanged. For stored results, the table is named after the script, the node and a `version` that the user changes when the code changes meaning; on request (`version="auto"`) a digest of the code and wiring upstream is a column of the key instead. A structural fingerprint of the node and of everything upstream of it (names, bindings, fixed defaults, conditionals) is stored with the table. If the graph has since been wired differently, the table is refused, and persistence is off with a reason, until a new version names a new table.

= Conditional inputs

A conditional input $i$ of node $n$ has labelled sources $(ℓ_1, s_1), …, (ℓ_m, s_m)$, where each source is a node, an explicit parameter or a constant; a _decider_ $d$; and a _choice_ $"ch" ∈ {1, …, m} ∪ {⊥}$, where $"ch"(σ) = j$ if $ℓ_j$ equals the value of $d$, and $⊥$ if no label matches or the value is not known yet. There are three kinds of decider:

- an explicit parameter, as `method` in the example: a Condition edge, which passes the parameter itself;
- a node returning a plain value (`bool`, `int`, `str`, an enum or a `Literal`): a Decision edge, which, like Data, makes $n$ wait and passes all of the node's parameters, but whose result only chooses and is not given to $n$;
- none, as in `conditional([quick, exact])`: the input becomes an implicit parameter $(n, i)$ itself, whose choices are the labels.

*Schematic and effective graph.* The _schematic graph_ $G^*$ treats every branch as in use: each node or parameter source $s_j$ is joined to $n$ by an edge of its own kind $k_j ∈ {"Data", "Argument"}$ (a constant has no edge). Given $σ$, the _effective graph_ $G_σ$ is obtained from $G^*$ by relabelling the edge of every source that is not chosen:
$ (s_j, k_j, n) ⟹ (s_j, "Branch", n) quad "for" j ≠ "ch"(σ). $
A Branch edge orders, but carries nothing and passes nothing. In @graph, the edge from `exact` to `report` is a Branch edge. The engine keeps the graph in step with the parameter values: when a decider changes, it builds $G_σ$ again, together with its index, so the rest of the code needs no special cases for conditionals. The construction has four properties:

- *It is well defined.* Each rule relabels an edge of its own, and nothing is added or deleted, so the order of rewriting does not matter and $G_σ$ is unique. In terms of algebraic graph transformation @ehrig, these are non-overlapping relabelling rules, which are trivially confluent.
- *The shape does not change.* $k_j$ and Branch both order, so $G_"ord"$, its topological order and the drawn layout are the same for every $σ$. They are checked once, on $G^*$: choosing can neither create a cycle nor move a box on the screen.
- *Parameter sets shrink.* $Θ_σ (n) ⊆ Θ^*(n)$, where $Θ^*$ is computed on $G^*$; the parameters that only unchosen branches have drop out. In the example, $"exact.tol" ∈ Θ^*("report") ∖ Θ_σ ("report")$, so editing `tol` recomputes nothing that is in use.
- *Choices can be staged.* While a deciding node has not finished, $"ch" = ⊥$ and every source of the input is a Branch edge; $n$ waits on its Decision edge, and $G_σ$ is refined once the value arrives. An input that may be empty (typed `T | None`, or with a default) accepts $⊥$; any other input then fails, saying why.

*Use and demand.* Choosing a branch must not cause the other branches to be computed. A node that is taken only through conditional inputs, or that is only upstream of such nodes, is _on demand_, like a node declared `lazy=True`: it is computed only when something in use takes it or a view shows it. A node that nothing in use takes from is _inactive_, and a parameter that only inactive nodes have is _not in use_ and is greyed in the UI. In the example, `quick` and `exact` are both on demand. With `method` set to `"quick"`, `exact` is inactive and `exact.tol` is greyed.

*Disabled nodes.* A set of nodes $X$ may be switched off, by the script, by the user, or for want of a connection to an input which needs one. A node is then _off_ if it is in $X$, or some node it takes from is off along a Data, Override or Decision edge of $G_σ$, or it has in $Θ_σ (n)$ a parameter which an off node defines. Branch edges, and the edges which only order or draw, carry nothing and so spread nothing: the same switch may leave a node off under one $σ$ and computed under another. A node which is off has no instance to evaluate; it is not part of any key, so results kept from before remain valid once it is switched on.

*Storage across choices.* The results of different choices should live in one table, so the table of a `persist` node is made from $G^*$: its columns are $Θ^*(n)$. The graph in which no branch is chosen, $G_⊥$, gives an under-approximation $Θ_⊥ (n)$ of what every choice has; the columns in $Θ^*(n) ∖ Θ_⊥ (n)$ may be null, and are null where a choice leaves them out. The fingerprint contains the whole conditional (the decider, the labels and the sources) but not the choice, and rows of different choices are told apart by their values. In the example, the table of `report` has the columns `load.path`, `threshold`, `method`, `quick.order` and `exact.tol`. Every column except `method` may be null, because $Θ_⊥ ("report") = {"method"}$: everything else reaches `report` through a branch. This is a conservative choice. Constants are not part of the fingerprint, so changing one calls for a new `version`.

= Evaluation and interaction

*One evaluation.* The engine is a pure state machine over $G_σ$: it decides what runs, and other processes run the Python. Each node is in one of these states:

- _Waiting_: some $π ∈ Θ(n)$ has no value;
- _Pending_ or _Running_: underway, waiting for its inputs or executing;
- _Done_, _Failed_ or _UpstreamFailed_;
- one of three gates under the user's control: _Idle_ (on demand and not wanted), _Blocked_ (`confirm=True`, awaiting a click) and _Cancelled_.

A node is _wanted_ if it is not on demand, if a view shows it, or if a wanted node that is in use takes from it. Demand therefore flows upstream along the edges that carry a result in $G_σ$, and never along Branch edges, which is why unchosen branches are not computed. A wanted node whose key is found, in memory or in the database, is taken from there instead of computed. Otherwise it is started once every source that carries a result to it is Done. In short, the engine evaluates the wanted part of $G_σ$ in topological order and skips every node whose key it finds.

*Across evaluations.* Setter, Select and Feedback edges write to $σ$, never to results. A setter is a function given to a node that works only while the node handles a user event, such as a click in an interactive plot. A select sets parameters from a row that the user clicked. Either way, the engine gets a new assignment and evaluates again. The system as a whole is thus a loop
$ σ_(t+1) = σ_t ⊕ u_t, $
where the update $u_t$ (from the user, setters and selections) is computed from results under $σ_t$, and every cycle of the program passes through this step boundary. Within a step, $"ord"$ must forbid a node to set a parameter upstream of itself, because its key would then depend on its own result. Feedback is the one exception, and it is harmless because the update only enters at step $t+1$: an interactive view shows the parameter that it sets, and is simply evaluated again. Edits and Table edges are similar. A node that edits annotations writes drafts, the nodes that read the table see only saved records (through the digest $h(D(n))$), and saving is the step boundary.

*Where nodes run.* With the web UI, a node marked `browser=True` is computed in the browser. Only browser nodes may take from browser nodes, so the set of browser nodes is closed under successors and data flows one way, from server to browser. Each side runs the same engine on its own part of the graph.

== Evaluation under a tree of assignments

So far there is one assignment $σ$, the one the user edits. A user comparing values, or a job over them, wants results under several assignments at once, without disturbing $σ$ and without computing twice what two assignments have in common.

*Contexts.* Let $C$ be a finite tree of _contexts_ with root $0$, and let each context $c ≠ 0$ have a parent $"parent"(c)$ and a partial map $δ_c : Π ⇀ "Val"$, the values it _sets_. The assignment of a context is inherited along the tree:
$ σ_0 = σ, quad σ_c (π) = cases(δ_c (π) &"if" π ∈ "dom" δ_c, σ_("parent"(c)) (π) &"otherwise.") $
A change of $σ(π)$ therefore reaches exactly the contexts $c$ for which no context on the path from $c$ up to the root, the root excluded, sets $π$. The limits are also per context: for a parameter defined by a node, $λ_c (π)$ is what that node returned in $c$, and a value entered outside it leaves $π$ without a value in $c$ rather than being clamped or replaced by the parent's (one which $λ_c$ no longer allows gives way to the default). Each context has its own effective graph $G_(σ_c)$ (§5), with its own deciders' values and its own parameter sets $Θ_c = Θ_(σ_c)$. In Plexure the contexts directly below $0$ are the user's _scopes_, a tree with any number of tops in which each scope sets some values (a top one starting with copies of the defaults) and a tab is a leaf (a job's combinations hang below the scope of the job); the _main_ scope is the one the session computes every node not on demand in. Where the text below says "the root" it means this main context, the one the others are compared with.

*Instances.* What is computed is not a pair (node, context) but an _instance_
$ "inst"(n, c) = (n, thick σ_c|_(Θ_c (n)), thick h(D_c (n))), $
the key of §4 taken in the context's own effective graph, with $D_c (n)$ the stored data $n$ reads under $σ_c$; the restriction is a partial function, so its domain $Θ_c (n)$ is part of it. Evaluation maps every pair $(n, c)$ to its instance, and results, states and runs belong to instances. Two contexts share the result of $n$ exactly when they resolve it to the same instance. The restriction is enough to decide this, because it also fixes the branches upstream of $n$: the decider of a conditional upstream of $n$ is either a parameter, which a Condition edge passes into $Θ(n)$, or a node, whose whole parameter set a Decision edge passes, so that, the functions being deterministic, its result is the same too. Equal instances have thus been computed in the same effective graph, from the same values. In the example, let $c_1$ set `threshold` to 0.7 and $c_2$ set `method` to `"exact"`:

#figure(
  table(columns: (auto, auto, auto, auto), stroke: 0.4pt + luma(160), inset: 3.5pt, align: (left, center, center, center),
    table.header([*Node*], [*Root*], [$c_1$: `threshold` = 0.7], [$c_2$: `method` = `"exact"`]),
    [`load`], [$a$], [$a$], [$a$],
    [`clean`], [$b$], [$b'$], [$b$],
    [`quick`], [$q$], [$q'$], [inactive],
    [`exact`], [inactive], [inactive], [$e$],
    [`report`], [$r$], [$r'$], [$r''$],
  ),
  caption: [Instances of the example in three contexts, all showing `report`. Equal letters are one instance, computed once: `load` is shared by all three, `clean` by the root and $c_2$, which does not set anything in $Θ("clean")$. Nine instances are computed for the twelve pairs $(n, c)$ that are wanted.],
) <instances>

*Inheritance and invalidation.* When $δ_c$ or $σ$ changes, the contexts affected resolve their nodes again, and only the nodes with a changed parameter in $Θ_c (n)$ get another instance. An instance that no context resolves to any more is released: its run is stale, its result is dropped unless the memory cache keeps it under its key, where any context finds it again. An instance that another context still resolves to is untouched. Conversely, a change that the key cannot see, such as Recompute, is a change of the instance, and every context resolving to it sees the new result: the same values give the same result. Clearing stored results is per node, over all its keys, as the stored table is the node's function $r_n$ and not a context's.

*Wanted instances.* In the root a node is wanted as described above. Below the root, a node is wanted in $c$ only if a view in $c$ shows it, a node wanted in $c$ takes from it, or it defines a parameter such a node takes (its limits in $c$ come from it), lazy or not; otherwise a job would compute the whole graph at every point. The instances to compute are the closure of $\{"inst"(n, c) : n "wanted in" c\}$ under taking inputs. The cost of evaluating the whole tree is the number of distinct wanted instances, not $|C| dot |N|$, and a context differing from the root only in parameters near the sinks of the graph costs only those sinks.

*Overrides as hidden contexts.* An Override edge $(u, "Override", n)$ with substitution $ρ$ is evaluated in this tree: the input of $n$ in context $c$ takes $"inst"(u, c')$, where $c'$ is a _hidden_ child of $c$ with $δ_(c') = ρ$, made when $n$ is wanted in $c$ and shared by all inputs of $c$ with the same $ρ$. Then $σ_(c') = σ_c ⊕ ρ$, and $"inst"(u, c')$ is the instance of $u$ under that assignment, which any other context agreeing on $σ|_(Θ(u))$ shares, the root among them: setting `method` to `"exact"` in the root finds `solve` done. Overrides thus need no copies of nodes, and results kept by key are found from either side. A change that drops $"inst"(u, c')$, as Recompute in a third context sharing it, also drops what $n$ computed from it in $c$.

*Priority.* A context is either foreground (the user is looking) or background (a job). The scheduler starts instances wanted by foreground contexts first, and one wanted only by background contexts only while no run of a foreground instance is underway; a background run is not preempted. Priority decides when an instance is computed, never what its result is, since that depends on the instance alone: a background context that later turns out to share an instance with the root simply finds it done. Some things are not simply a matter of values: debug display (a node debugged in a context, and so what depends on it, is a different instance from the same values undebugged, as its function must actually run; contexts debugging it share it, and a job's contexts never debug) and the browser, which computes browser nodes for the main context only; in other contexts the server computes them.

= Related work

*Build systems.* Mokhov, Mitchell and Peyton Jones @alacarte describe a build system as a scheduler plus a rebuilder. Plexure's scheduler is topological, which suffices because its dependencies are static (_applicative_, in their terms). Its keys are what they call _deep constructive traces_: a result is stored under the values of the terminal inputs it was computed from, $Θ(n)$, rather than under hashes of its immediate inputs. This lets a stored result be found without computing anything upstream (a stored `report` is found without loading the data). The price is _early cutoff_: if a new threshold leaves the result of `clean` unchanged, `quick` still runs again.

*Selective functors.* Conditional inputs are an instance of _selective applicative functors_ @selective: computations whose effects are chosen by earlier results, with all possible effects declared in advance. Static analysis of such a computation gives an over-approximation (every branch taken) and an under-approximation (no branch taken) of its effects. These are $G^*$ and $G_⊥$ of §5, used for the columns of a table and for which of them may be null.

*Incremental and demand-driven computation.* Self-adjusting computation @acar and Adapton @adapton record dependencies dynamically, at a fine grain, and re-execute after changes; Adapton is demand-driven, like on-demand nodes. Plexure deliberately works at the coarse level of whole Python functions, with dependencies declared before anything runs, so that the graph can be drawn, checked and used as a UI before anything is computed.

*Input addressing.* Nix @nix names a build output by a hash of everything it is built from, which allows sharing and caching across machines and time. Plexure's key $(n, σ|_(Θ(n)), h(D(n)))$ is that idea applied to the results of interactive analysis, with the parameter values kept readable, as columns of a table, instead of hashed.

*Spreadsheets and Python tools.* A spreadsheet is the classic instance of the model: cells are nodes and input cells are parameters. Several Python tools also derive a dataflow graph from code (Hamilton, Kedro, marimo). Plexure adds the typed edges, the keys over $Θ$, and conditionals that keep the graph's shape fixed.

= Summary

#table(columns: (auto, 1fr, 1fr), stroke: 0.4pt + luma(160), inset: 4pt,
  table.header([*Aspect*], [*What it gives*], [*In the code*]),
  [Typed], [Edge kinds $K$ with $"ord"$, $"res"$, $"pass"$; each meaning defined once.], [`graph/edges.rs`: `EdgeKind`],
  [Acyclic], [$G_"ord"$ is a DAG, checked on every addition; a topological schedule. Feedback and Table are outside it.], [`graph/builder.rs`: `try_add`, `build`, `check_targets`; `graph/index.rs`: `sort`],
  [Attributed], [Parameters $Π$, explicit or implicit, with types, limits and values; assignment $σ$.], [`graph.rs`: `ParamKey`, `Parameter`; `value.rs`: `Limits`],
  [Symbolic], [Results are terms over $Θ(n)$; the key $(n, σ|_(Θ(n)), h(D(n)))$ gives invalidation, caching and storage.], [`Graph::parameter_set`; `cache.rs`: `Key`; `database.rs`: `table`],
  [Instantiated], [$G^* ⟹ G_σ$ by relabelling unchosen sources to Branch; the shape is invariant and $Θ_σ ⊆ Θ^*$.], [`Graph::choose`, `all_branches`, `no_branches`, `on_demand`, `inactive`],
  [Evaluated], [The wanted part of $G_σ$, in topological order; all feedback crosses a step boundary.], [`engine.rs`: `NodeState`, `Engine::needed`; `select.rs`],
  [Contextual], [A tree of assignments $σ_c$ by inheritance; $(n, c)$ resolves to the instance $(n, σ_c|_(Θ_c (n)), h(D_c (n)))$, shared by all contexts agreeing on it.], [`engine/contexts.rs`, `engine/chosen.rs`, `engine/instances.rs`: `Instance`, `Resolved`],
  [Substituted], [An Override edge passes $Θ^ρ (u) ∖ "dom" ρ$ and is evaluated in a hidden child context setting $ρ$.], [`graph/index.rs`: `parameters_under`; `Engine::overriding`],
)

#set text(size: 8pt)
#bibliography(title: [References], style: "ieee", bytes(
  "alacarte:
  type: article
  title: Build systems à la carte
  author: ['Mokhov, Andrey', 'Mitchell, Neil', 'Peyton Jones, Simon']
  date: 2018
  parent: {type: periodical, title: Proceedings of the ACM on Programming Languages, volume: 2, issue: ICFP}
selective:
  type: article
  title: Selective applicative functors
  author: ['Mokhov, Andrey', 'Lukyanov, Georgy', 'Marlow, Simon', 'Dimino, Jeremie']
  date: 2019
  parent: {type: periodical, title: Proceedings of the ACM on Programming Languages, volume: 3, issue: ICFP}
acar:
  type: thesis
  title: Self-adjusting computation
  author: Acar, Umut A.
  date: 2005
  genre: PhD thesis
  organization: Carnegie Mellon University
adapton:
  type: article
  title: 'Adapton: composable, demand-driven incremental computation'
  author: ['Hammer, Matthew A.', 'Khoo, Yit Phang', 'Hicks, Michael', 'Foster, Jeffrey S.']
  date: 2014
  parent: {type: proceedings, title: PLDI}
nix:
  type: thesis
  title: The purely functional software deployment model
  author: Dolstra, Eelco
  date: 2006
  genre: PhD thesis
  organization: Utrecht University
ehrig:
  type: book
  title: Fundamentals of Algebraic Graph Transformation
  author: ['Ehrig, Hartmut', 'Ehrig, Karsten', 'Prange, Ulrike', 'Taentzer, Gabriele']
  date: 2006
  publisher: Springer
"))
