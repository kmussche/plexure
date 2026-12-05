# A pytest plugin (`-p imgui_first`, see nix/checks/pytest.nix).
#
# Import order matters for two native libraries: where polars comes from nixpkgs it
# links jemalloc, and a Dear ImGui Bundle imported after it frees memory of glibc's
# malloc with jemalloc's free: a segmentation fault. So the bundle comes first, where
# it is there.
try:
    import imgui_bundle  # noqa: F401  # pyright: ignore[reportUnusedImport,reportMissingImports]
except ImportError:
    pass
