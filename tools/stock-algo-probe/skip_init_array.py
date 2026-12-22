#!/usr/bin/env python3
"""Experimental: zero DT_INIT_ARRAYSZ in a copy of an Android ELF64 library.

Static C++/TFLite constructors in stock libraries assume bionic libc/libc++
globals. When testing whether the exported C algorithm entry points themselves
can run on glibc, this lets the library map without executing those
constructors. It is a probe-only change, never applied to original files.
"""
import struct
import sys

TAG_INIT_ARRAYSZ = 27  # DT_INIT_ARRAYSZ


def patch(path: str) -> None:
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
        sh_link = struct.unpack_from("<I", data, off + 0x28)[0]
        sections.append((sh_name, sh_type, sh_offset, sh_size, sh_link))
    str_off = sections[e_shstrndx][2]
    str_size = sections[e_shstrndx][3]
    names = bytes(data[str_off:str_off + str_size])

    def name_at(idx: int) -> str:
        end = names.find(b"\0", idx)
        return names[idx:end].decode("ascii", "replace")

    for sh_name, _sh_type, sh_offset, sh_size, _ in sections:
        if name_at(sh_name) != ".dynamic":
            continue
        for off in range(sh_offset, sh_offset + sh_size, 16):
            tag, val = struct.unpack_from("<QQ", data, off)
            if tag == TAG_INIT_ARRAYSZ and val != 0:
                struct.pack_into("<Q", data, off + 8, 0)
                with open(path, "wb") as f:
                    f.write(data)
                print(f"zeroed DT_INIT_ARRAYSZ ({val} bytes) in {path}")
                return
        print(f"{path}: DT_INIT_ARRAYSZ not found")
        return
    print(f"{path}: no .dynamic section")


if __name__ == "__main__":
    for arg in sys.argv[1:]:
        patch(arg)
