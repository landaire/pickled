"""Generate the pickles used by the `mem_compare` example.

Usage: python3 genmemdata.py [output-dir]   (default: target/memdata)

Typical workloads go to <output-dir>, hostile inputs that attack decoder
memory or stack go to <output-dir>/pathological.
"""

import os
import pickle
import random
import struct
import sys


class Template:
    def __init__(self, i, rng):
        self.name = f"template-{i}"
        self.stats = {f"stat{j}": rng.random() for j in range(20)}
        self.curve = [rng.random() for _ in range(100)]


class Entity:
    def __init__(self, i, template, rng):
        self.id = i
        self.template = template
        self.pos = (rng.random(), rng.random(), rng.random())


def flat_ints(rng):
    return list(range(2_000_000))


def unique_strings(rng):
    return [f"{i:08x}-{rng.getrandbits(64):016x}" for i in range(500_000)]


def records(rng):
    return [
        {
            "id": i,
            "name": f"item{i}",
            "tags": ["common", "rare" if i % 7 == 0 else "plain"],
            "pos": (rng.random(), rng.random(), rng.random()),
        }
        for i in range(200_000)
    ]


def shared_lists(rng):
    curves = [[rng.random() for _ in range(200)] for _ in range(500)]
    return [curves[i % len(curves)] for i in range(100_000)]


def shared_dicts(rng):
    stats = [{f"stat{j}": rng.random() for j in range(20)} for _ in range(500)]
    return [stats[i % len(stats)] for i in range(100_000)]


def shared_objects(rng):
    templates = [Template(i, rng) for i in range(500)]
    return [Entity(i, templates[i % len(templates)], rng) for i in range(100_000)]


WORKLOADS = [flat_ints, unique_strings, records, shared_lists, shared_dicts, shared_objects]


def billion_laughs():
    # Level k is [level k-1, level k-1]. A decoder that expands shared
    # references into copies builds 2**40 nodes.
    level = []
    for _ in range(40):
        level = [level, level]
    return pickle.dumps(level, protocol=2)


def shared_string():
    s = "x" * 1024
    return pickle.dumps([s] * 1_000_000, protocol=4)


def shared_blob():
    # A 1 MiB bytes object referenced 5,000 times: 5 GiB when copied per reference.
    blob = bytes(range(256)) * 4096
    return pickle.dumps([blob] * 5_000, protocol=4)


def memoize_chain():
    # A 1 KiB string memoized 4,000,000 times in a row. Each MEMOIZE stores
    # the stack top again, so a decoder that copies memo values on store
    # holds 4 GiB of copies.
    string = b"X" + struct.pack("<I", 1024) + b"x" * 1024
    return b"\x80\x04" + string + b"\x94" * 4_000_000 + b"."


def deep_lists():
    n = 100_000
    return b"\x80\x02" + b"]" * n + b"a" * (n - 1) + b"."


def deep_tuples():
    n = 5_000
    return b"\x80\x02)" + b"\x85" * n + b"."


def deep_dicts():
    # {0: {0: ... {}}} nested 100,000 deep, built with SETITEM.
    n = 100_000
    return b"\x80\x02" + b"}K\x00" * n + b"}" + b"s" * n + b"."


def deep_marks():
    # 100,000 MARKs closed by 100,000 TUPLEs: nested tuples via the mark stack.
    n = 100_000
    return b"\x80\x02" + b"(" * n + b"t" * n + b"."


def sparse_memo():
    # LONG_BINPUT / LONG_BINGET at ids near 2**32. A memo indexed by id in a
    # dense array would need billions of slots.
    ids = [0xFFFF_FFFE - 1_000_003 * i for i in range(1000)]
    body = b"".join(b"]r" + struct.pack("<I", i) for i in ids)
    gets = b"".join(b"j" + struct.pack("<I", i) for i in ids)
    return b"\x80\x02(" + body + gets + b"t."


def huge_binunicode():
    # BINUNICODE claiming 4 GiB - 1 with 3 bytes behind it.
    return b"\x80\x02X" + struct.pack("<I", 0xFFFF_FFFF) + b"abc"


def huge_binbytes8():
    # BINBYTES8 claiming 1 TiB with 3 bytes behind it.
    return b"\x80\x04\x8e" + struct.pack("<Q", 1 << 40) + b"abc"


def huge_frame():
    # FRAME claiming 1 TiB, followed by a small valid pickle body.
    return b"\x80\x04\x95" + struct.pack("<Q", 1 << 40) + b"K\x01."


PATHOLOGICAL = [
    billion_laughs,
    shared_string,
    shared_blob,
    memoize_chain,
    deep_lists,
    deep_tuples,
    deep_dicts,
    deep_marks,
    sparse_memo,
    huge_binunicode,
    huge_binbytes8,
    huge_frame,
]


def write(path, data):
    with open(path, "wb") as f:
        f.write(data)
    print(f"{path}: {len(data)} bytes")


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join("target", "memdata")
    os.makedirs(out, exist_ok=True)
    for workload in WORKLOADS:
        rng = random.Random(0)
        write(os.path.join(out, f"{workload.__name__}.pickle"), pickle.dumps(workload(rng), protocol=4))

    pathological = os.path.join(out, "pathological")
    os.makedirs(pathological, exist_ok=True)
    for generate in PATHOLOGICAL:
        write(os.path.join(pathological, f"{generate.__name__}.pickle"), generate())


if __name__ == "__main__":
    main()
