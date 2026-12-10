"""Tells Plexure's Logging panel what Python's ``logging`` records.

Everything Python would log anyway is passed on, and everything from DEBUG up which
the code of the script and of its directory logs. No handler is added (which would
make ``logging.basicConfig`` do nothing) and no level is set, so what the script's own
handlers get, and what is printed to the terminal, stays as it is.
"""

import logging
import os
import sys
import threading
import time
import traceback
from pathlib import Path

# Longer messages are cut.
MAX_MESSAGE = 10_000

# The node a thread computes, as `name`, and the id of the run as `run`.
node = threading.local()


class Capture:
    def __init__(self, send, script: Path) -> None:
        self.send = send
        # Forked processes would write into the middle of what Plexure reads.
        self.pid = os.getpid()
        # As compiled code names its files.
        self.directory = os.path.join(str(script.parent), "")
        self.stem = script.stem
        self.excluded = tuple(
            os.path.join(str(path), "")
            for path in (Path(__file__).parent, sys.prefix, sys.base_prefix)
        )
        # Whether the code of a file is the user's, by the file.
        self.files: dict[str, bool] = {}

    def own(self, filename: str) -> bool:
        """Whether ``filename`` is the script or a module next to or below it."""
        own = self.files.get(filename)
        if own is None:
            parts = Path(filename).parts
            own = (
                filename.startswith(self.directory)
                and "site-packages" not in parts
                and "dist-packages" not in parts
                # A virtual environment or Plexure itself next to the script.
                and not any(
                    filename.startswith(path) and path.startswith(self.directory)
                    for path in self.excluded
                )
            )
            self.files[filename] = own
        return own

    def from_own_code(self) -> bool:
        """Whether the logging call being made is in the user's code."""
        frame = sys._getframe(1)
        while frame is not None:
            filename = frame.f_code.co_filename
            if filename not in (__file__, logging.__file__):
                return self.own(filename)
            frame = frame.f_back
        return False

    def install(self) -> None:
        enabled = logging.Logger.isEnabledFor
        call_handlers = logging.Logger.callHandlers

        def is_enabled_for(logger, level):
            if enabled(logger, level):
                return True
            return (
                level >= logging.DEBUG
                and not logger.disabled
                and logger.manager.disable < level
                and self.from_own_code()
            )

        def handle(logger, record):
            self.record(record)
            # Not what is only made for the panel.
            if enabled(logger, record.levelno) or not self.own(record.pathname):
                call_handlers(logger, record)

        logging.Logger.isEnabledFor = is_enabled_for  # pyright: ignore[reportAttributeAccessIssue]
        logging.Logger.callHandlers = handle  # pyright: ignore[reportAttributeAccessIssue]

    def record(self, record: logging.LogRecord) -> None:
        if os.getpid() != self.pid:
            return
        try:
            try:
                message = record.getMessage()
            except Exception:
                message = f"{record.msg!r} % {record.args!r}"
            if record.exc_info and record.exc_info[0] is not None:
                message += "\n" + "".join(traceback.format_exception(*record.exc_info))
            if record.stack_info:
                message += "\n" + record.stack_info
            message = message.rstrip("\n")
            if len(message) > MAX_MESSAGE:
                message = message[:MAX_MESSAGE] + "…"
            name = record.name
            if name.split(".")[0] == "__plexure__":
                # The name the script is imported as says nothing.
                name = self.stem + name.removeprefix("__plexure__")
            clock = time.strftime("%H:%M:%S", time.localtime(record.created))
            self.send(
                {
                    "event": "log",
                    "record": {
                        "time": f"{clock}.{int(record.msecs):03d}",
                        "level": record.levelno,
                        "level_name": str(record.levelname),
                        "logger": name,
                        "message": message,
                        "node": getattr(node, "name", None),
                        "run": getattr(node, "run", None),
                    },
                }
            )
        except Exception:  # noqa: S110
            # Logging must not make what logs fail.
            pass
