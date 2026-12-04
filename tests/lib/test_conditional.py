import enum
from typing import Literal

import pytest

import plexure
from plexure import Parameter, bind, conditional, node


@pytest.fixture(autouse=True)
def fresh_graph():
    plexure.clear_graph()
    yield
    plexure.clear_graph()


def binding(name: str, inp: str):
    g = plexure.graph()
    found = next(n for n in g["nodes"] if n["name"] == name)
    return next(i for i in found["inputs"] if i["name"] == inp)


@pytest.fixture
def fast(fresh_graph):
    @node()
    def fast() -> int:
        return 1

    return fast


@pytest.fixture
def slow(fresh_graph):
    @node()
    def slow() -> int:
        return 2

    return slow


def test_one_source_is_taken_where_a_bool_is_true():
    flag = Parameter[bool]("flag")

    @node()
    def a() -> int:
        return 1

    @node()
    @bind(v=conditional(a, flag))
    def use(v: int | None) -> int:
        return v or 0

    inp = binding("use", "v")
    assert inp["binding"] == {
        "kind": "conditional",
        "condition": 0,
        "branches": [{"label": "true", "source": {"kind": "node", "node": 0}}],
        "optional": True,
        "chosen": None,
    }
    assert "choices" not in inp


def test_the_condition_can_be_given_by_keyword_or_position():
    flag = Parameter[bool]("flag")

    @node()
    def a() -> int:
        return 1

    @node()
    @bind(v=conditional(a, condition=flag), w=conditional(a, flag))
    def use(v: int | None, w: int | None) -> int:
        return 0

    assert binding("use", "v")["binding"] == binding("use", "w")["binding"]
    with pytest.raises(TypeError, match="needs a condition"):
        conditional(a)
    with pytest.raises(TypeError):
        conditional(a, flag, condition=flag)  # type: ignore[call-overload]


def test_a_mapping_chooses_by_the_value_of_a_parameter(fast, slow):
    class Mode(enum.Enum):
        FAST = 1
        SLOW = 2

    mode = Parameter[Mode]("mode")
    size = Parameter[int]("size")

    @node()
    @bind(v=conditional({Mode.FAST: fast, Mode.SLOW: slow}, mode))
    def by_enum(v: int) -> int:
        return v

    # Which values there are is not known: a missing key is an error when it
    # happens, not before.
    @node()
    @bind(v=conditional({1: fast, 2: size, 3: 30}, size))
    def by_int(v: int) -> int:
        return v

    enum_branches = binding("by_enum", "v")["binding"]["branches"]
    assert [b["label"] for b in enum_branches] == ["FAST", "SLOW"]
    int_binding = binding("by_int", "v")["binding"]
    assert [b["label"] for b in int_binding["branches"]] == ["1", "2", "3"]
    assert [b["source"]["kind"] for b in int_binding["branches"]] == [
        "node",
        "parameter",
        "constant",
    ]


def test_literal_and_bool_conditions_say_when_they_choose_a_source_for_every_value(
    fast, slow
):
    which = Parameter[Literal["a", "b"]]("which")
    flag = Parameter[bool]("flag")

    @node()
    @bind(
        v=conditional({"a": fast, "b": slow}, which),
        w=conditional({True: fast, False: 0}, flag),
    )
    def total(v: int, w: int) -> int:
        return v + w

    assert binding("total", "w")["binding"]["branches"][1]["label"] == "false"
    # Without one for `b`, and no way to do without.
    with pytest.raises(TypeError, match="choose no source"):

        @node()
        @bind(v=conditional({"a": fast}, which))
        def partial(v: int) -> int:
            return v

    @node()
    @bind(v=conditional({"a": fast}, which))
    def partial_with_none(v: int | None) -> int:
        return v or 0

    @node()
    @bind(v=conditional({"a": fast}, which))
    def partial_with_default(v: int = 5) -> int:
        return v


def test_a_list_of_options_makes_the_input_a_choice(fast, slow):
    other = Parameter[int]("other")

    @node()
    @bind(v=conditional([fast, slow, other, 7]))
    def pick(v: int) -> int:
        return v

    inp = binding("pick", "v")
    assert inp["choices"] == {
        "options": ["fast", "slow", "other", "7"],
        "multiple": False,
    }
    assert inp["binding"]["condition"] is None
    kinds = [b["source"]["kind"] for b in inp["binding"]["branches"]]
    assert kinds == ["node", "node", "parameter", "constant"]


def test_what_cannot_be_a_condition_or_a_key_is_refused(fast, slow):
    number = Parameter[int]("number")
    real = Parameter[float]("real")
    which = Parameter[Literal["a", "b"]]("which")
    with pytest.raises(TypeError, match="Parameter\\[bool\\]"):
        conditional(fast, number)
    with pytest.raises(TypeError, match="cannot be a value of a condition of type int"):
        conditional({"a": fast}, number)
    with pytest.raises(TypeError, match="not float"):
        conditional({1.5: fast}, real)
    with pytest.raises(ValueError, match="not one of the values"):
        conditional({"c": fast}, which)
    with pytest.raises(TypeError, match="takes no condition"):
        conditional([fast, slow], which)
    with pytest.raises(TypeError, match="constants go in a mapping or a list"):
        conditional(5, Parameter[bool]("flag"))
    with pytest.raises(ValueError, match="two of the options"):
        conditional([fast, fast])
    with pytest.raises(ValueError, match="at least one"):
        conditional([])
    with pytest.raises(TypeError, match="Parameter"):
        conditional(fast, fast)


def test_the_marker_is_only_for_bind(fast, slow):
    with pytest.raises(TypeError, match="conditional"):
        bind(v=object())
    with pytest.raises(TypeError, match="no parameter `nope`"):

        @node()
        @bind(nope=conditional([fast, slow]))
        def pick(v: int) -> int:
            return v


def test_the_result_of_a_node_can_be_the_condition(fast, slow):
    @node()
    def method() -> Literal["fast", "slow"]:
        return "fast"

    @node()
    @bind(v=conditional({"fast": fast, "slow": slow}, method))
    def pick(v: int) -> int:
        return v

    inp = binding("pick", "v")
    assert inp["binding"]["kind"] == "conditional"
    assert inp["binding"]["by_node"] == 2
    assert "condition" not in inp["binding"] or inp["binding"]["condition"] is None
    assert [b["label"] for b in inp["binding"]["branches"]] == ["fast", "slow"]
    # Nothing to choose by the user: it is no parameter of the input.
    assert inp.get("choices") is None
    assert inp["binding"]["optional"] is False


def test_a_node_which_returns_a_bool_chooses_one_source(fast):
    @node()
    def ready() -> bool:
        return True

    @node()
    @bind(v=conditional(fast, ready))
    def use(v: int | None) -> int:
        return v or 0

    inp = binding("use", "v")
    assert inp["binding"]["by_node"] == 1
    assert [b["label"] for b in inp["binding"]["branches"]] == ["true"]
    assert inp["binding"]["optional"] is True
    with pytest.raises(TypeError, match="needs a default"):

        @node()
        @bind(v=conditional(fast, ready))
        def strict(v: int) -> int:
            return v


def test_the_result_of_a_node_says_which_branch_it_chooses(fast, slow):
    from plexure import _plexure

    class Level(enum.Enum):
        LOW = 1
        HIGH = 2

    @node()
    def literal() -> Literal["fast", "slow"]:
        return "fast"

    @node()
    def level() -> Level:
        return Level.LOW

    @node()
    def count() -> int:
        return 3

    @node()
    def unused() -> bool:
        return True

    @node()
    @bind(
        a=conditional({"fast": fast, "slow": slow}, literal),
        b=conditional({Level.LOW: fast, Level.HIGH: slow}, level),
        c=conditional({3: fast}, count),
    )
    def pick(a: int, b: int, c: int | None) -> int:
        return a

    decisions = _plexure.node_decisions()
    by_name = {n["name"]: d for n, d in zip(plexure.graph()["nodes"], decisions)}
    # Only what decides something is asked for.
    assert by_name["unused"] is None and by_name["fast"] is None
    assert by_name["count"] == ("int", None)
    assert by_name["literal"][1] == [("fast", "fast"), ("slow", "slow")]
    assert by_name["level"][1] == [("LOW", Level.LOW), ("HIGH", Level.HIGH)]


def test_what_cannot_decide_is_refused(fast):
    @node()
    def real() -> float:
        return 1.0

    @node()
    def frame() -> list[int]:
        return [1]

    class Mode(enum.Flag):
        A = 1
        B = 2

    @node()
    def mode() -> Mode:
        return Mode.A

    for bad in (real, frame, mode):
        with pytest.raises(TypeError, match="can only be a Parameter"):
            conditional({"a": fast}, bad)

    # A key which is not a value of what the node returns.
    @node()
    def literal() -> Literal["a", "b"]:
        return "a"

    with pytest.raises(ValueError, match="not one of the values"):
        conditional({"c": fast}, literal)


def test_a_mapping_without_a_condition_makes_the_input_a_choice_by_its_keys(fast, slow):
    @node()
    @bind(v=conditional({"quick one": fast, "slow one": slow, "const": 7}))
    def pick(v: int) -> int:
        return v

    inp = binding("pick", "v")
    assert inp["binding"]["condition"] is None
    assert inp["choices"]["options"] == ["quick one", "slow one", "const"]
    with pytest.raises(ValueError, match="two of the keys"):
        conditional({1: fast, "1": slow})
