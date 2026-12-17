"""PhoLogToLabStreamingLayer package (src layout).

Provides the GUI application and LSL logging functionality.
"""

import sys
from importlib.abc import Loader, MetaPathFinder
from importlib.machinery import ModuleSpec
from importlib.util import find_spec
from pathlib import Path

__all__ = []

# keyboard 0.13.5 (no newer release) builds a CFRange with the wrong ctypes
# signature and aborts inside CFDataGetBytes on Apple Silicon. Only the Darwin
# backend is substituted; Windows and Linux still load the published module.
_KEYBOARD_LAYOUT_PATCHES = (
    ("CFIndex = ctypes.c_uint64", "CFIndex = ctypes.c_long"),
    (
        "Carbon.CFDataGetBytes.argtypes = [CFDataRef] #, CFRange, UInt8",
        "Carbon.CFDataGetBytes.argtypes = [CFDataRef, CFRange, ctypes.c_void_p]",
    ),
    (
        "Carbon.CFDataGetBytes(k_layout, CFRange(0, k_layout_size), ctypes.byref(k_layout_buffer))",
        "Carbon.CFDataGetBytes(k_layout, CFRange(0, k_layout_size), ctypes.cast(k_layout_buffer, ctypes.c_void_p))",
    ),
)


class _PatchedSourceLoader(Loader):
    def __init__(self, source: str):
        self._source = source

    def create_module(self, spec):
        return None

    def exec_module(self, module):
        exec(compile(self._source, module.__spec__.origin, "exec"), module.__dict__)


class _DarwinKeyboardLayoutFix(MetaPathFinder):
    def find_spec(self, fullname, path, target=None):
        if fullname != "keyboard._darwinkeyboard":
            return None
        sys.meta_path.remove(self)
        try:
            real = find_spec(fullname)
        finally:
            if self not in sys.meta_path:
                sys.meta_path.insert(0, self)
        if real is None or not real.origin:
            return None
        source = Path(real.origin).read_text(encoding="utf-8")
        patched = source
        for old, new in _KEYBOARD_LAYOUT_PATCHES:
            patched = patched.replace(old, new, 1)
        if patched == source:
            return None
        return ModuleSpec(fullname, _PatchedSourceLoader(patched), origin=real.origin, is_package=False)


if not any(isinstance(finder, _DarwinKeyboardLayoutFix) for finder in sys.meta_path):
    sys.meta_path.insert(0, _DarwinKeyboardLayoutFix())

