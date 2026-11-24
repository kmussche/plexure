"""plexure: Python library written in Rust."""

from ._plexure import add, version

__version__ = version()
__all__ = ["__version__", "add", "version"]
