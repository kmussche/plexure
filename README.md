# Plexure

[![PyPI version](https://img.shields.io/pypi/v/plexure.svg)](https://pypi.org/project/plexure/)
[![Python versions](https://img.shields.io/pypi/pyversions/plexure.svg)](https://pypi.org/project/plexure/)
[![CI](https://github.com/kmussche/plexure/actions/workflows/ci.yml/badge.svg)](https://github.com/kmussche/plexure/actions/workflows/ci.yml)
[![License](https://img.shields.io/pypi/l/plexure.svg)](https://github.com/kmussche/plexure/blob/main/LICENSE)

Plexure turns Python functions into a graph. You see the graph in a window or in a browser.
You change a value. plexure runs again only the functions that depend on it.

Plexure is developed for my own use cases; maintenance follows my needs, not a roadmap.
The ideas are mine; the implementation was written entirely by AI, which I directed, reviewed and tested.

## Install

Plexure needs Python 3.11 or later. The wheels are for Linux (x86_64) only.

```sh
uv add plexure     # add it to a project
uvx plexure web    # try it without an install
```

## Example

```python
import plexure
from plexure import Parameter, bind, node

scale = Parameter[float]("scale")

@node()
def base() -> int:
    return 42

@node()
@bind(value=base, factor=scale)
def result(value: int, factor: float) -> float:
    return value * factor

if __name__ == "__main__":
    plexure.show()
```

Run the file. A window opens with two nodes and one input. Enter a value for `scale`.
plexure then shows the result.

Use `plexure.show(web=True)` to open the interface in a browser.

Additional examples can be found in the `examples` directory.

## What it can do

- Keep results in memory (`cache=True`) or on disk across restarts (`persist=True`).
- Show tables, images, plots and structured data.
- Let you select a table row to set parameters.
- Run some nodes in the browser.

## Documentation

- Run `plexure docs` to read the guide in a terminal. It is also in the UI, in the Help menu.
- [The guide on GitHub](https://github.com/kmussche/plexure/blob/main/python/plexure/guide.md)
- Run `plexure agent setup --help` to learn how to give an AI coding agent the guide as a skill.

## Safety

The web interface runs your Python code when you ask. It listens on `localhost` only.
Do not use `--host` on a network that you do not trust.

## Licence

MIT. The notices of the included software are in **Help → About plexure**.
