"""Generate the pickles used by the `mem_compare` example.

Usage: python3 genmemdata.py [output-dir]   (default: target/memdata)
"""

import os
import pickle
import random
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


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join("target", "memdata")
    os.makedirs(out, exist_ok=True)
    for workload in WORKLOADS:
        rng = random.Random(0)
        path = os.path.join(out, f"{workload.__name__}.pickle")
        with open(path, "wb") as f:
            pickle.dump(workload(rng), f, protocol=4)
        print(f"{path}: {os.path.getsize(path)} bytes")


if __name__ == "__main__":
    main()
