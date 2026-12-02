"""Draws :class:`plexure.ImGui` without a window: the events of the UI go into a
Dear ImGui context, and the triangles it wants drawn go back (see
``plexure-core/src/imgui.rs``).

Importing this imports ``imgui_bundle``.
"""

# imgui_bundle is optional, so type checkers need not find it.
# pyright: reportMissingImports=false

import contextlib
import threading
import time
import traceback
from typing import Any

from imgui_bundle import imgui, implot

from plexure import _logging, _setter
from plexure.ext.imgui import _gl as _imgui_gl

# Dear ImGui has one current context.
LOCK = threading.RLock()
# Frames after the last event, for what takes one to show: sizes of new windows,
# hovering, popups.
SETTLE = 2
# The size before a UI says one.
SIZE = (640, 480)

# Dear ImGui's own textures are numbered from here, so that smaller numbers are
# those of OpenGL.
FIRST_TEXTURE = 1 << 30
# The OpenGL context, ``False`` if there cannot be one; made with the first view.
_GL: Any = None


def opengl() -> Any:
    """Needs ``LOCK``."""
    global _GL
    if _GL is None:
        try:
            _GL = _imgui_gl.GL()
        except Exception as error:
            print(f"plexure: no OpenGL for ImGui views: {error}")
            _GL = False
            _forbid_opengl_widgets(f"there is no OpenGL: {error}")
    return _GL


# What ImmVision draws with textures of OpenGL, which it crashes the process
# over (not even raising) if there is no context.
OPENGL_WIDGETS = (
    "image",
    "image_display",
    "image_display_resizable",
    "inspector_add_image",
    "inspector_show",
)


def _forbid_opengl_widgets(why: str) -> None:
    """Makes what needs OpenGL raise, so that ``draw`` shows the error."""
    from imgui_bundle import immvision

    def refuse(*args: Any, **kwargs: Any) -> Any:
        raise RuntimeError(f"ImmVision needs OpenGL, and {why}")

    for name in OPENGL_WIDGETS:
        setattr(immvision, name, refuse)


BUTTONS = {1: 0, 2: 2, 3: 1}
KEYS = {
    "left": "left_arrow",
    "right": "right_arrow",
    "up": "up_arrow",
    "down": "down_arrow",
    "escape": "escape",
    "enter": "enter",
    "backspace": "backspace",
    "delete": "delete",
    "home": "home",
    "end": "end",
    "pageup": "page_up",
    "pagedown": "page_down",
    "tab": "tab",
}


class Context:
    """The Dear ImGui context of a node: where its windows are, which widget is
    held, and the textures."""

    def __init__(self) -> None:
        with LOCK:
            self.imgui = imgui.create_context()
            self.activate_imgui()
            self.implot = implot.create_context()
            io = imgui.get_io()
            io.set_ini_filename("")
            io.set_log_filename("")
            io.backend_flags |= (
                imgui.BackendFlags_.renderer_has_textures.value
                | imgui.BackendFlags_.renderer_has_vtx_offset.value
            )
            # A failing ``draw`` must not take the context with it.
            io.config_error_recovery_enable_assert = False
        # By number: version, width, height, whether unsmoothed, and RGBA.
        self.textures: dict[int, tuple[int, int, int, bool, bytes]] = {}
        self.next_texture = FIRST_TEXTURE
        self.version = 0
        self.last = time.monotonic()
        # The draw data last sent, to send nothing if it is the same.
        self.sent: Any = None
        # Of the view it was sent for.
        self.sent_for: Any = None

    def activate_imgui(self) -> None:
        imgui.set_current_context(self.imgui)

    def activate(self) -> None:
        self.activate_imgui()
        implot.set_current_context(self.implot)

    def update_textures(self) -> None:
        """Does what Dear ImGui asks of a renderer, keeping copies for the UI."""
        for texture in imgui.get_platform_io().textures:
            status = texture.status
            if status == imgui.ImTextureStatus.ok:
                continue
            if status == imgui.ImTextureStatus.destroyed:
                continue
            if status == imgui.ImTextureStatus.want_destroy:
                self.textures.pop(texture.get_tex_id(), None)
                texture.set_tex_id(0)
                texture.set_status(imgui.ImTextureStatus.destroyed)
                continue
            if status == imgui.ImTextureStatus.want_create:
                number = self.next_texture
                self.next_texture += 1
                texture.set_tex_id(number)
            else:
                number = texture.get_tex_id()
            pixels = texture.get_pixels_array()
            data = pixels.tobytes()
            if texture.bytes_per_pixel == 1:
                # Only alpha: white of that opacity.
                white = bytearray(b"\xff") * (4 * len(data))
                white[3::4] = data
                data = bytes(white)
            self.keep(number, texture.width, texture.height, False, data)
            texture.set_status(imgui.ImTextureStatus.ok)

    def keep(
        self, number: int, width: int, height: int, nearest: bool, data: bytes
    ) -> None:
        """Notes a texture, as another version if it changed."""
        old = self.textures.get(number)
        if old is None or old[1:] != (width, height, nearest, data):
            self.version += 1
            self.textures[number] = (self.version, width, height, nearest, data)

    def read_textures(self, used: set[int]) -> None:
        """Takes those of OpenGL which are drawn with, and forgets the others."""
        gl = opengl()
        for number in [n for n in self.textures if n < FIRST_TEXTURE]:
            if number not in used:
                del self.textures[number]
        if gl:
            for number in used:
                if 0 < number < FIRST_TEXTURE:
                    self.keep(number, *gl.read(number))


def _address(data: int, size: int) -> bytes:
    import ctypes

    return ctypes.string_at(data, size) if size else b""


class View:
    """The view of one result."""

    def __init__(self, context: Context, value: Any, node: str, dark: bool) -> None:
        self.context = context
        self.value = value
        self.node = node
        self.dark = dark
        self.info = {
            "width": SIZE[0],
            "height": SIZE[1],
            "channels": 4,
            "dtype": "uint8",
            "figure": True,
            "source": "imgui",
        }

    def pixels(self, index: int) -> dict:
        raise TypeError("an ImGui view has no picture")

    def render(self, plot: dict) -> dict:
        raise TypeError("an ImGui view has no picture")

    def interact(self, query: dict) -> tuple[dict, bytes]:
        """Deals with the events of a query: what is to be drawn now (but for the
        bytes) and the bytes, empty if it looks as before."""
        scale = query["dpi_percent"] / 100
        size = query["width"] / scale, query["height"] / scale
        errors: list[str] = []
        # What was set, by parameter.
        calls: dict = {}
        events = query["events"]
        # Only the user's own actions may set parameters, not timers.
        user = any(event["kind"] != "tick" for event in events)
        with LOCK:
            context = self.context
            context.activate()
            _logging.node.name = self.node
            try:
                io = imgui.get_io()
                io.display_size = imgui.ImVec2(*size)
                io.display_framebuffer_scale = imgui.ImVec2(scale, scale)
                if self.dark:
                    imgui.style_colors_dark()
                else:
                    imgui.style_colors_light()
                handling = _setter.handling(calls) if user else contextlib.nullcontext()
                gl = opengl()
                with gl.current() if gl else contextlib.nullcontext():
                    with handling:
                        # A frame for each event, so that none hides another.
                        for event in events:
                            self.event(io, event, scale)
                            self.frame(size, errors)
                        for _ in range(SETTLE):
                            self.frame(size, errors)
                    meta, data = self.take(query)
            finally:
                _logging.node.name = None
        fps = self.value.fps
        meta.update(
            {
                "width": query["width"],
                "height": query["height"],
                "error": errors[-1] if errors else None,
                "timer_ms": max(1, round(1000 / fps)) if fps else None,
                "set": [[parameter, value] for parameter, value in calls.items()],
            }
        )
        return meta, data

    def event(self, io: Any, event: dict, scale: float) -> None:
        kind = event["kind"]
        if "x" in event and kind != "key":
            io.add_mouse_pos_event(event["x"] / scale, event["y"] / scale)
        if kind in ("press", "release"):
            io.add_mouse_button_event(BUTTONS[event["button"]], kind == "press")
        elif kind == "scroll":
            io.add_mouse_wheel_event(0, event["step"])
        elif kind == "leave":
            limit = 3.4e38
            io.add_mouse_pos_event(-limit, -limit)
        elif kind == "key":
            self.key(io, event["key"], event["down"])

    def key(self, io: Any, name: str, down: bool) -> None:
        ctrl = name.startswith("ctrl+")
        name = name.removeprefix("ctrl+")
        if name in KEYS:
            key = getattr(imgui.Key, KEYS[name])
        elif ctrl and len(name) == 1 and name.isalpha():
            key = getattr(imgui.Key, name)
        else:
            # Text which was typed.
            if down and not ctrl and len(name) == 1:
                io.add_input_character(ord(name))
            return
        if ctrl:
            io.add_key_event(imgui.Key.mod_ctrl, down)
        io.add_key_event(key, down)

    def frame(self, size: tuple[float, float], errors: list[str]) -> None:
        io = imgui.get_io()
        now = time.monotonic()
        # At least what a frame takes, at most what still looks like one.
        io.delta_time = min(max(now - self.context.last, 1 / 60), 0.1)
        self.context.last = now
        imgui.new_frame()
        try:
            imgui.set_next_window_pos((0, 0))
            imgui.set_next_window_size(size)
            flags = (
                imgui.WindowFlags_.no_decoration.value
                | imgui.WindowFlags_.no_move.value
                | imgui.WindowFlags_.no_saved_settings.value
                | imgui.WindowFlags_.no_bring_to_front_on_focus.value
            )
            imgui.begin("##plexure", None, flags)
            try:
                self.value.draw()
            except Exception as error:
                tb = error.__traceback__ and error.__traceback__.tb_next
                text = "".join(traceback.format_exception(type(error), error, tb))
                if not errors:
                    traceback.print_exception(type(error), error, tb)
                errors.append(text.strip())
            finally:
                imgui.end()
        finally:
            imgui.render()
            self.context.update_textures()

    def take(self, query: dict) -> tuple[dict, bytes]:
        """What the last frame draws, as far as the UI does not have it."""
        context = self.context
        draw = imgui.get_draw_data()
        context.read_textures(
            {
                command.tex_ref.get_tex_id()
                for commands in draw.cmd_lists
                for command in commands.cmd_buffer
                if command.elem_count
            }
        )
        have = {t["id"]: t["version"] for t in query.get("held") or []}
        textures, chunks = [], []
        for number, (version, width, height, nearest, data) in context.textures.items():
            if have.get(number) != version:
                textures.append(
                    {
                        "id": number,
                        "version": version,
                        "width": width,
                        "height": height,
                        "nearest": nearest,
                    }
                )
                chunks.append(data)
        lists, buffers = [], []
        for commands in draw.cmd_lists:
            vertices, indices = commands.vtx_buffer, commands.idx_buffer
            buffers.append(
                _address(vertices.data_address(), vertices.size() * imgui.VERTEX_SIZE)
            )
            buffers.append(
                _address(indices.data_address(), indices.size() * imgui.INDEX_SIZE)
            )
            lists.append(
                {
                    "vertices": vertices.size(),
                    "indices": indices.size(),
                    "commands": [
                        {
                            "clip": list(command.clip_rect),
                            "texture": command.tex_ref.get_tex_id(),
                            "first_vertex": command.vtx_offset,
                            "first_index": command.idx_offset,
                            "indices": command.elem_count,
                        }
                        for command in commands.cmd_buffer
                        if command.elem_count
                    ],
                }
            )
        looks = lists, buffers
        same = looks == context.sent and context.sent_for is self
        if same and not textures and not query.get("full"):
            return {}, b""
        context.sent, context.sent_for = looks, self
        frame = {
            "textures": textures,
            "alive": list(context.textures),
            "lists": lists,
        }
        data = b"".join(chunks + buffers)
        return {"drawn": {"content": frame, "bytes": len(data)}}, data
