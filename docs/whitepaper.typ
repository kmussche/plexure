// Plexure graph model. Build with `just pdf`.
#set document(title: "Plexure graph model")
#set page(paper: "a4", margin: (x: 2cm, top: 1.8cm, bottom: 1.6cm), numbering: "1")
#set text(size: 9.5pt)
#set par(justify: true, leading: 0.55em, spacing: 0.7em)
#set heading(numbering: "1.")
#show heading: set block(above: 1em, below: 0.5em)
#show heading.where(level: 1): set text(size: 11pt)

#align(center)[
  #text(size: 15pt, weight: "bold")[Plexure graph model] \
  #text(size: 9pt)[Background for developers. The code is the authority: `graph.rs`, `graph/edges.rs`, `graph/builder.rs`.]
]

*Overview.* A plexure program is a #emph[parameterized compute graph]. Formally it is a typed, edge-labelled directed graph that is acyclic under an ordering relation, _attributed_ with parameters, read _symbolically_ (parameters are symbols, results are terms over them), and _instantiated_ into an effective graph by rewriting when conditional bindings are decided.

= Typed directed graph

Let $N$ be the set of nodes (decorated functions) and $P$ the set of explicit parameters; vertices are $V = N ⊎ P$. Edge kinds form a finite set
$K = {"Data", "Decision", "Query", "Argument", "Definition", "Setter", "Select", "Overlay", "Table", "Feedback", "Branch", "Condition"}$,
and the graph is $G = (V, E)$ with $E ⊆ V × K × V$ (a multigraph; `Graph::edges`). Every relation, however declared (an input binding, `select`, an overlay, the return annotation `Parameter[T]`), is one such edge, and what a kind means is defined only by a few predicates on $K$:

- $"ord" ⊆ K$: kinds that *order* (put source before target in computing and layout). All kinds except $"Feedback"$ and $"Table"$ (a table may be edited by what queries it).
- $"res" = {"Data", "Decision"}$: kinds that *carry a result*: the target waits for the source's result (and with Data, gets it).
- $"pass": K → {"all", "self", "none"}$: which parameters of the source affect the target (see §3).

*Acyclicity.* Let $G_"ord"$ be $G$ restricted to edges of kinds in $"ord"$. The invariant is that $G_"ord"$ is a DAG; it is guaranteed by construction (an input can only be bound to an existing node, so edges point to older vertices) and re-checked when a graph is received from a worker. A topological order of $G_"ord"$ is stored in the index. Feedback edges (a view setting a parameter that is upstream of it) are the only cycle-like feedback and are deliberately outside $"ord"$. The checked graph is immutable and carries an index of derived relations (edges by both ends, topological order, parameter sets).

= Attributed graph

Each node $n$ has an ordered list of typed inputs $I(n)$; an input $i$ has a binding $b(i)$: a node ($"Data"$), a parameter ($"Argument"$), a query, a setter, a conditional, and so on, or *none*. An input without binding yields an *implicit parameter*. The set of parameter keys is
$ Π = P ⊎ {(n, i) : n ∈ N, i ∈ I(n), b(i) = ⊥} $
Parameters are the attributes of the graph. Each $π ∈ Π$ carries a type $τ(π)$ and limits (range, choices) $λ(π)$, a default, and a current value. A node annotated `Parameter[T]` is a parameter _defined_ by computation (a $"Definition"$ edge); the worker may then refine $λ$ at run time. An _assignment_ is a partial map $σ : Π ⇀ "Val"$ with $σ(π) ∈ λ(π)$ where defined (user entry, or default when none was entered).

= Symbolic reading

Let $Θ(v) ⊆ Π$ be the parameters a vertex's result depends on:
$ Θ(v) = "own"(v) ∪ ⋃_((u, k, v) ∈ E) "pass"_k (u), quad "pass"_k (u) = cases(Θ(u) &"if pass"(k) = "all", {u} &"if pass"(k) = "self", ∅ &"if pass"(k) = "none") $
with $"own"(n)$ the implicit parameters of $n$ and $"own"(π) = {π}$. The recursion is well founded because $E$ restricted to the kinds with $"pass" ≠ "none"$ lies within $G_"ord"$. Read symbolically, the result of a node is a term $r_n (θ_1, …, θ_m)$ over the symbols $Θ(n)$; the graph as a whole is a family of such terms with shared symbols. Evaluating under $σ$ is a substitution, and the *cache and persistence key* of a node is exactly $(n, σ|_(Θ(n)))$ (plus a fingerprint of the code, for persistence). Consequently:

+ changing $σ(π)$ invalidates precisely $\{n : π ∈ Θ(n)\}$ (`downstream_nodes`, restricted to $"res"$ kinds), and nothing else;
+ results with equal restricted assignments are equal, so they may be shared, cached, and stored in a relation whose columns are $Θ(n)$;
+ selecting a row of a result inverts the symbolic relation: the parameters named by the select edge are set from the row ($"Select"$ edges), also for stored rows.

The symbols are also what the UI exposes: a parameter widget is a free symbol, a node result a term not yet evaluated.

= Conditional bindings and effective instantiation

A conditional input $i$ of node $n$ has $c = (d, (s_1, …, s_m), "ch")$: a *decider* $d$ (a parameter, or the result of a node returning a plain value, with an edge $"Condition"$ or $"Decision"$), candidate sources $s_j$ (each a node, a parameter or a constant), and a *choice* $"ch" ∈ {1..m} ∪ {⊥}$. The *schematic graph* $G^*$ takes every candidate as in use: each $s_j$ is joined to $n$ by an edge of its own kind $k_j ∈ {"Data", "Argument"}$ (`Graph::all_branches`; what a table of stored results is made from). The decider's edge is $"Condition"$ or $"Decision"$.

Given an assignment $σ$ (and, for node deciders, the decider's result), the choice is $"ch"(σ) = j$ where label $j$ matches the value of $d$. The *effective graph* $G_σ$ is obtained from $G^*$ by one local rewrite for every candidate that is not chosen:
$ (s_j, k_j, n) ⟹ (s_j, "Branch", n) quad (j ≠ "ch"(σ)) $
A $"Branch"$ edge orders but carries nothing and passes nothing ($"pass" = "none"$). Properties, each reflecting an invariant in the code (`Graph::choose`):

- *Local and confluent.* Each rule rewrites one distinct edge, so the rewrites commute; $G_σ$ is unique, and one step per conditional suffices (it terminates trivially). In the language of double-pushout graph transformation, $L = (s_j → n)$ labelled $k_j$, $R$ the same labelled $"Branch"$; the rule only relabels an edge and deletes nothing.
- *Acyclicity is invariant.* $"Branch" ∈ "ord"$ and $k_j ∈ "ord"$, so $G_"ord"$ is the same graph for every $σ$. Acyclicity and layout are checked and fixed once on $G^*$; instantiation can neither create a cycle nor move a node.
- *Symbols follow the choice.* $Θ_σ (n) ⊆ Θ^* (n)$, where $Θ^*$ is computed on $G^*$ with all branches active (`Graph::all_branches`). Parameters of an unchosen branch leave $Θ_σ$ (and are greyed in the UI), and a node that nothing in use consumes is _inactive_ and computed only on demand, like a lazy node.
- *Partial and staged.* If $σ(d)$ is unknown (a node decider not yet computed), $"ch" = ⊥$ and every candidate of that input is a $"Branch"$ edge; the effective graph is refined as values arrive.

Persistence uses $G^*$: the columns of a table are those of $Θ^*$ (those not in $Θ_σ$ are nullable) and the fingerprint contains the whole conditional but not the choice, so results of different choices live in one relation and are told apart by $σ|_(Θ_σ)$.

= Summary

#table(columns: (auto, 1fr), stroke: 0.4pt + luma(160), inset: 4pt,
  [*View*], [*What it gives*],
  [Directed, typed], [Edge kinds $K$ with predicates $"ord"$, $"res"$, $"pass"$; one definition of each meaning.],
  [Acyclic], [$G_"ord"$ is a DAG: gives a topological schedule; $"Feedback"$, $"Table"$ are outside.],
  [Attributed], [Parameters $Π$ (explicit or implicit) with types, limits and values, and assignment $σ$.],
  [Symbolic], [Results are terms over $Θ(n)$; keys $(n, σ|_(Θ(n)))$ give caching, invalidation, storage.],
  [Instantiated], [$G^* ⟹ G_σ$ by relabelling unchosen edges to Branch; order and acyclicity invariant, $Θ_σ ⊆ Θ^*$.],
)
