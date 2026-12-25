#!/usr/bin/env python3
"""Make a qcow2 disk image bigger in place, as `qemu-img resize` does: grow_qcow2.py FILE GIB

Ubuntu's cloud image is a 3.5 GB disk and UTM has no command-line resize. Growing only needs the
size and the L1 table length in the header, as long as the table's spare entries exist and are zero.
"""
import struct, sys

path, size = sys.argv[1], int(sys.argv[2]) << 30
with open(path, "r+b") as f:
    head = f.read(104)
    magic, version = struct.unpack(">4sI", head[:8])
    cluster_bits, old_size, _, l1_len, l1_at = struct.unpack(">IQIIQ", head[20:48])
    snapshots = struct.unpack(">I", head[60:64])[0]
    if magic != b"QFI\xfb" or version not in (2, 3) or snapshots:
        sys.exit(f"{path} is not a plain qcow2 image")
    if version == 3 and struct.unpack(">Q", head[72:80])[0] & 0x10:
        sys.exit("extended L2 entries are not supported")
    if size <= old_size:
        sys.exit(0)
    cluster = 1 << cluster_bits
    covers = cluster * (cluster // 8)  # bytes of disk per L1 entry
    need = -(-size // covers)
    room = -(-l1_len * 8 // cluster) * cluster // 8
    f.seek(l1_at + l1_len * 8)
    if need > room or any(f.read((need - l1_len) * 8)):
        sys.exit("no room to grow the L1 table")
    f.seek(24)
    f.write(struct.pack(">Q", size))
    f.seek(36)
    f.write(struct.pack(">I", max(need, l1_len)))
