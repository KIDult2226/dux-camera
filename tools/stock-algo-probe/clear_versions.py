#!/usr/bin/env python3
"""Clear Android bionic symbol-version references in a copy of an ELF64 .so.

Android bionic links with version node `LIBC`; glibc has no such node. We make
a test copy, rewrite every non-local `.gnu.version` entry to VER_NDX_GLOBAL,
and pair it with a stub libc/libm/libdl that defines the LIBC node so the
loader's verneed check succeeds while symbol lookup falls through to glibc.
"""
import struct
import sys


def clear(path: str) -> None:
    with open(path, "rb") as f:
        data = bytearray(f.read())
    if data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:
        raise SystemExit(f"{path}: not ELF64 little-endian")
    e_shoff = struct.unpack_from("<Q", data, 0x28)[0]
    e_shentsize, e_shnum, e_shstrndx = struct.unpack_from("<HHH", data, 0x3A)
    sections = []
    for i in range(e_shnum):
        off = e_shoff + i * e_shentsize
        sh_name, sh_type = struct.unpack_from("<II", data, off)
        sh_offset, sh_size = struct.unpack_from("<QQ", data, off + 0x18)
        sections.append((sh_name, sh_type, sh_offset, sh_size))
    str_off = sections[e_shstrndx][2]
    str_size = sections[e_shstrndx][3]
    names = bytes(data[str_off:str_off + str_size])

    def name_at(idx: int) -> str:
        end = names.find(b"\0", idx)
        return names[idx:end].decode("ascii", "replace")

    found = False
    for sh_name, _sh_type, sh_offset, sh_size in sections:
        if name_at(sh_name) != ".gnu.version":
            continue
        found = True
        count = sh_size // 2
        for i in range(1, count):
            struct.pack_into("<H", data, sh_offset + i * 2, 1)
    if not found:
        print(f"{path}: no .gnu.version (nothing to clear)")
        return
    with open(path, "wb") as f:
        f.write(data)
    print(f"cleared {path}")


if __name__ == "__main__":
    for arg in sys.argv[1:]:
        clear(arg)
