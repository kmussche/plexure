"""An OpenGL context without a window, for what uploads textures of its own, such
as ImmVision: the textures it draws with are read back for the UI.

EGL's surfaceless platform through ``ctypes``, so nothing else is needed than the
system's ``libEGL``, ``libGL`` and a driver (Mesa renders in software without a
GPU). Linux only; elsewhere, or without those, ImGui views work but not what
needs OpenGL.
"""

# imgui_bundle is optional, so type checkers need not find it.
# pyright: reportMissingImports=false

import contextlib
import ctypes
from collections.abc import Iterator
from typing import Any

EGL_PLATFORM_SURFACELESS_MESA = 0x31DD
EGL_OPENGL_API = 0x30A2
GL_TEXTURE_2D = 0x0DE1
GL_TEXTURE_WIDTH = 0x1000
GL_TEXTURE_HEIGHT = 0x1001
GL_TEXTURE_MAG_FILTER = 0x2800
GL_NEAREST = 0x2600
GL_RGBA = 0x1908
GL_UNSIGNED_BYTE = 0x1401


class GL:
    """Raises if there cannot be one."""

    def __init__(self) -> None:
        from imgui_bundle import hello_imgui

        egl = ctypes.CDLL("libEGL.so.1")
        pointer = ctypes.c_void_p
        egl.eglGetProcAddress.restype = pointer
        address = egl.eglGetProcAddress(b"eglGetPlatformDisplayEXT")
        if not address:
            raise RuntimeError("EGL has no platforms")
        get_display = ctypes.CFUNCTYPE(pointer, ctypes.c_uint, pointer, pointer)
        display = get_display(address)(EGL_PLATFORM_SURFACELESS_MESA, None, None)
        egl.eglInitialize.argtypes = [pointer] * 3
        if not display or not egl.eglInitialize(display, None, None):
            raise RuntimeError("EGL has no surfaceless display")
        egl.eglBindAPI.argtypes = [ctypes.c_uint]
        egl.eglCreateContext.restype = pointer
        egl.eglCreateContext.argtypes = [pointer] * 4
        egl.eglMakeCurrent.argtypes = [pointer] * 4
        egl.eglBindAPI(EGL_OPENGL_API)
        context = egl.eglCreateContext(display, None, None, None)
        if not context:
            raise RuntimeError("EGL could not make an OpenGL context")
        self.egl, self.display, self.context = egl, display, context
        self.gl: Any = ctypes.CDLL("libGL.so.1")
        with self.current():
            if not hello_imgui.init_gl_loader():
                raise RuntimeError("OpenGL could not be loaded")

    @contextlib.contextmanager
    def current(self) -> Iterator[None]:
        """Makes it current on this thread; one at a time."""
        # The API is a matter of the thread.
        self.egl.eglBindAPI(EGL_OPENGL_API)
        if not self.egl.eglMakeCurrent(self.display, None, None, self.context):
            raise RuntimeError("the OpenGL context cannot be used")
        try:
            yield
        finally:
            self.egl.eglMakeCurrent(self.display, None, None, None)

    def read(self, texture: int) -> tuple[int, int, bool, bytes]:
        """Width, height, whether it is magnified without smoothing, and RGBA."""
        gl = self.gl
        gl.glBindTexture(GL_TEXTURE_2D, texture)
        values = []
        for name in (GL_TEXTURE_WIDTH, GL_TEXTURE_HEIGHT):
            value = ctypes.c_int()
            gl.glGetTexLevelParameteriv(GL_TEXTURE_2D, 0, name, ctypes.byref(value))
            values.append(value.value)
        width, height = values
        filtering = ctypes.c_int()
        gl.glGetTexParameteriv(
            GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, ctypes.byref(filtering)
        )
        data = ctypes.create_string_buffer(width * height * 4)
        if width and height:
            gl.glGetTexImage(GL_TEXTURE_2D, 0, GL_RGBA, GL_UNSIGNED_BYTE, data)
        gl.glBindTexture(GL_TEXTURE_2D, 0)
        return width, height, filtering.value == GL_NEAREST, data.raw[: len(data)]
