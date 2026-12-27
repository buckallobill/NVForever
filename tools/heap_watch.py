#!/usr/bin/env python3
"""Names for a `NVF_HEAP_WATCH` log (engine/nvforever/src/heap_watch.rs).

    python tools/heap_watch.py <nvforever.exe> <run log>

The build's nvforever.pdb must lie beside the exe. Prints every heap watch line, each place
followed by its functions, innermost first. Windows only.
"""
from __future__ import annotations

import ctypes
import re
import sys
from ctypes import wintypes as W
from pathlib import Path

MARK = "heap watch: "
MADE = " made at "
# The allocator's own functions, on every place.
SKIP = ("heap_watch::", "SaysWhenEmpty", "__rust_alloc", "__rust_realloc", "__rustc", "alloc::alloc::")


def readable(name: str) -> str:
    """The words of a mangled Rust name (`_RNvCs..._4pdbt4main`: `pdbt::main`); others unchanged."""
    if not re.match(r"_?R[A-Z]", name):
        return name
    rest = re.sub(r"(?<=[A-Za-z])s[0-9A-Za-z]*_(?=[0-9])", "", name)
    words, at = [], 0
    while found := re.compile(r"[0-9]+").search(rest, at):
        start = found.end() + rest.startswith("_", found.end())
        word = rest[start:start + int(found.group())]
        whole = len(word) == int(found.group()) and re.fullmatch(r"[A-Za-z_]\w*", word)
        if whole:
            words.append(word)
        at = start + len(word) if whole else found.end()
    return "::".join(words) or name


class SymbolInfo(ctypes.Structure):
    _fields_ = [("SizeOfStruct", W.ULONG), ("TypeIndex", W.ULONG), ("Reserved", ctypes.c_uint64 * 2),
                ("Index", W.ULONG), ("Size", W.ULONG), ("ModBase", ctypes.c_uint64), ("Flags", W.ULONG),
                ("Value", ctypes.c_uint64), ("Address", ctypes.c_uint64), ("Register", W.ULONG),
                ("Scope", W.ULONG), ("Tag", W.ULONG), ("NameLen", W.ULONG), ("MaxNameLen", W.ULONG),
                ("Name", ctypes.c_char * 1024)]


class Names:
    BASE = 0x1_4000_0000

    def __init__(self, exe: Path):
        self.dbg = dbg = ctypes.WinDLL("dbghelp", use_last_error=True)
        dbg.SymInitialize.argtypes = [W.HANDLE, ctypes.c_char_p, W.BOOL]
        dbg.SymLoadModuleEx.restype = ctypes.c_uint64
        dbg.SymLoadModuleEx.argtypes = [W.HANDLE, W.HANDLE, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint64,
                                        W.DWORD, ctypes.c_void_p, W.DWORD]
        dbg.SymFromAddr.argtypes = [W.HANDLE, ctypes.c_uint64, ctypes.POINTER(ctypes.c_uint64),
                                    ctypes.POINTER(SymbolInfo)]
        self.handle = W.HANDLE(1)
        dbg.SymSetOptions(0x2)  # undecorated names
        if not dbg.SymInitialize(self.handle, str(exe.parent).encode(), False):
            raise OSError(f"no symbols: error {ctypes.get_last_error()}")
        if not dbg.SymLoadModuleEx(self.handle, None, str(exe).encode(), None, self.BASE, 0, None, 0):
            raise OSError(f"cannot load {exe}: error {ctypes.get_last_error()}")
        self.known: dict[str, str] = {}

    def of(self, offset: str) -> str:
        if offset == "-":
            return "(outside the exe)"
        if offset not in self.known:
            info = SymbolInfo()
            info.SizeOfStruct = SymbolInfo.Name.offset + 4  # sizeof(SYMBOL_INFO), its name one character and padding
            info.MaxNameLen = 1023
            past = ctypes.c_uint64()
            # A return address is the call's next instruction: one back is inside the call.
            at = self.BASE + int(offset, 16) - 1
            ok = self.dbg.SymFromAddr(self.handle, at, ctypes.byref(past), ctypes.byref(info))
            self.known[offset] = readable(info.Name.decode(errors="replace")) if ok else f"?{offset}"
        return self.known[offset]


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print(__doc__)
        return 2
    exe = Path(argv[1]).resolve()
    if not exe.with_suffix(".pdb").exists():
        print(f"no {exe.with_suffix('.pdb').name} beside {exe}", file=sys.stderr)
        return 1
    names = Names(exe)
    with open(argv[2], encoding="utf-8", errors="replace") as log:
        for line in log:
            if MARK not in line:
                continue
            head, made, place = line.rstrip().partition(MADE)
            print(head)
            if made:
                for name in map(names.of, place.split()):
                    if not any(s in name for s in SKIP):
                        print(f"        {name}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
