"""Build an offline replay bank. Do not publish any outputs derived from real traces."""

import argparse
import collections
import gzip
import hashlib
import json
import os
import random
import re
import struct
import zlib
from pathlib import Path


def encode(obj):
    return json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode()


def example(turns):
    for kind in ("QQ", "Pi"):
        for j in range(turns):
            content = [
                {"type": "input_text", "text": f"Check the results for operation {j}."}
            ]
            if kind == "QQ" or j % 5 == 0:
                content.append(
                    {"type": "input_image", "image_url": "__BENCH_IMAGE_24576__"}
                )
            tail = [
                {"role": "user", "content": content},
                {
                    "type": "function_call",
                    "name": "read_file",
                    "arguments": "{}",
                    "call_id": f"call_{j}",
                },
                {
                    "type": "function_call_output",
                    "call_id": f"call_{j}",
                    "output": f"File {j} contains the latest data.",
                },
            ]
            yield {
                "k": kind,
                "session": int(kind == "Pi"),
                "prefix": j * 3,
                "previous": j * 3,
                "length": (j + 1) * 3,
                "tail": tail,
                "controls": {
                    "tools": [
                        {
                            "type": "function",
                            "name": "read_file",
                            "description": "Read a file",
                            "parameters": {"type": "object", "properties": {}},
                        }
                    ]
                },
            }


def screen_turns(count):
    """Grow a screenshot history by two frames interleaved with text-only turns."""
    previous = 0
    next_id = 0
    for j, n in enumerate((count - 2, 0, 1, 0, 1)):
        tail = []
        if j == 0:
            tail.append({"role": "user", "content": "Inspect this desktop."})
        for _ in range(n):
            call = f"call_step_{next_id}"
            tail.append(
                {
                    "type": "function_call",
                    "name": "inspect_screen",
                    "arguments": "{}",
                    "call_id": call,
                }
            )
            tail.append(
                {
                    "type": "function_call_output",
                    "call_id": call,
                    "output": [
                        {"type": "input_text", "text": "Screen state"},
                        {"type": "input_image", "image_url": "__BENCH_IMAGE_120000__"},
                    ],
                }
            )
            next_id += 1
        tail.append(
            {
                "role": "user",
                "content": [
                    {
                        "type": "input_text",
                        "text": f"Verify the current screen, step {j}.",
                    }
                ],
            }
        )
        yield {
            "k": "Frames",
            "session": 0,
            "prefix": previous,
            "previous": previous,
            "length": previous + len(tail),
            "tail": tail,
            "controls": {
                "tools": [
                    {
                        "type": "function",
                        "name": "inspect_screen",
                        "description": "Read the current screen.",
                        "parameters": {"type": "object", "properties": {}},
                    }
                ]
            },
        }
        previous += len(tail)


def records(path, turns):
    if not path:
        yield from example(turns)
        return
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rb") as file:
        for line in file:
            if line.strip():
                yield json.loads(line)


def tag(x):
    if isinstance(x, list):
        return [tag(v) for v in x]
    if not isinstance(x, dict):
        return x
    if x.get("truncated") is True and "omitted_bytes" in x:
        size = int(x["omitted_bytes"])
        if not 0 <= size <= 64 << 20:
            raise ValueError("Invalid placeholder size")
        return ("omitted text " * (size // 13 + 1))[:size]
    ret = {k: tag(v) for k, v in x.items()}
    for field in ("text", "content", "output", "instructions"):
        if isinstance(ret.get(field), str):
            ret[field] = "__RID__: " + ret[field]
    if isinstance(ret.get("call_id"), str):
        ret["call_id"] = "__RID__" + ret["call_id"]
    return ret


def templates(records, root):
    tracks = collections.defaultdict(list)
    histories = collections.defaultdict(list)
    sizes = []

    def replace(match):
        if len(sizes) >= 10000:
            raise ValueError("Frame index overflow. Split the input traces.")
        sizes.append(int(match[1]))
        return f"__FRAME_{len(sizes) - 1}__".encode()

    for r in records:
        if r["k"] not in ("Pi", "QQ", "Frames"):
            continue
        s = int(r["session"])
        previous = histories[s]
        prefix = int(r["prefix"])
        if len(previous) != r["previous"] or not 0 <= prefix <= len(previous):
            raise ValueError("Missing parent or invalid prefix")
        items = previous[:prefix]
        for node in r["tail"]:
            b = encode(tag(node))
            if b"__FRAME_" in b:
                raise ValueError("Reserved marker in input")
            items.append(re.sub(rb"__BENCH_IMAGE_(\d+)__", replace, b))
        if len(items) != r["length"] or tracks[s] and r["k"] != tracks[s][0]["K"]:
            raise ValueError("Invalid history length or mixed session")
        histories[s] = items
        controls = {
            k: v
            for k, v in r["controls"].items()
            if k
            in {
                "tools",
                "tool_choice",
                "instructions",
                "parallel_tool_calls",
                "reasoning",
                "text",
            }
        }
        ctl = encode(tag(controls))[1:-1]
        n = len(tracks[s])
        delta = bool(previous and prefix == len(previous) < len(items))
        for suffix, group in [("full", items), ("delta", items[prefix:])]:
            if suffix == "delta" and not delta:
                continue
            payload = (
                b","
                + (ctl + b"," if ctl else b"")
                + b'"input":['
                + b",".join(group)
                + b"]}"
            )
            (root / f"{s}_{n}.{suffix}").write_bytes(payload)
        images = [int(ix) for ix in re.findall(rb"__FRAME_(\d+)__", b"".join(items))]
        tracks[s].append(
            {
                "K": r["k"],
                "S": s,
                "N": n,
                "P": prefix,
                "Nodes": len(items),
                "Tokens": r.get("tokens", 0),
                "Delta": delta,
                "Images": images,
            }
        )
    return tracks, sizes


def select(tracks, count, steps):
    paths = {}
    for kind in ("QQ", "Pi"):
        options = [v for v in tracks.values() if v[0]["K"] == kind and len(v) > 1]
        if not options:
            raise ValueError(f"No {kind} trajectory with at least two turns")
        candidates = [(v, n) for v in options for n in range(len(v) - 1)]
        random.Random(667).shuffle(candidates)
        for i in range(count):
            if i % 4 == 1 or (i % 4 == 0) != (kind == "QQ"):
                continue
            v, n = candidates[(i // 4 * 13 + i % 4) % len(candidates)]
            if i == 0:
                v = max(options, key=len)
                n = len(v) // 2
            if i in (2, 3):
                v = max(options, key=len)
                n = 37 if i == 2 else 81
            paths[i] = [v[(n + j) % len(v)] for j in range(steps)]
    paths[4999] = max(tracks.values(), key=lambda v: max(x["Tokens"] for x in v))
    return paths


def fixture(index):
    # The identifier is encoded in pixel values, not in ignorable metadata.
    def block(kind, b):
        return (
            struct.pack(">I", len(b))
            + kind
            + b
            + struct.pack(">I", zlib.crc32(kind + b))
        )

    pixels = random.Random(index).randbytes(128 * 64 * 3)
    rows = b"".join(b"\x00" + pixels[i : i + 384] for i in range(0, len(pixels), 384))
    return (
        b"\x89PNG\r\n\x1a\n"
        + block(b"IHDR", struct.pack(">IIBBBBB", 128, 64, 8, 2, 0, 0, 0))
        + block(b"IDAT", zlib.compress(rows))
        + block(b"IEND", b"")
    )


def make_cleaning(folder, path):
    import tiktoken

    codec = tiktoken.get_encoding("o200k_base")
    text = (
        path.read_text()
        if path
        else "Extract the invoice number, date, and total from each row.\n" * 3200
    )
    body = codec.encode_ordinary(text)
    if len(body) < 30100:
        raise ValueError("Supply at least 30,100 cleaning source tokens")

    def fit(prefix, tokens, n):
        size = n - len(codec.encode_ordinary(prefix))
        for _ in range(12):
            v = codec.decode(tokens[:size])
            actual = len(codec.encode_ordinary(prefix + v))
            if actual == n:
                return v
            size += n - actual
        raise ValueError("Cannot fit cleaning text")

    for i in range(48):
        start = (i * 17881) % (len(body) - 30100)
        value = fit("T00000: job00000 ", body[start : start + 30100], 30000)
        (folder / f"clean{i}").write_bytes(encode(value)[1:-1])
    out = fit(
        "T00000: ",
        codec.encode_ordinary(
            "Processed 00001 rows and normalized whitespace.\n" * 500
        ),
        2000,
    )
    (folder / "out").write_text(out)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--output", type=Path, required=True)
    selection = cli.add_mutually_exclusive_group()
    selection.add_argument("--trace", type=Path)
    selection.add_argument(
        "--screens",
        type=int,
        choices=(32, 128, 256),
        help="Prepare a five-turn screenshot series for --case long",
    )
    cli.add_argument("--clean-text", type=Path)
    cli.add_argument(
        "--variants",
        type=Path,
        help="Pre-rendered unique PNG/JPEG frames named by lane*10000+frame",
    )
    cli.add_argument("--clients", type=int, default=32, choices=[4, 32, 256, 4096])
    cli.add_argument("--steps", type=int, default=12)
    args = cli.parse_args()
    os.umask(0o077)
    root = args.output
    root.mkdir(parents=True, exist_ok=False)
    req = root / "requests"
    req.mkdir()
    frames = root / "variants"
    frames.mkdir()
    if args.screens:
        tracks, sizes = templates(screen_turns(args.screens), req)
        paths = {4999: tracks[0]}
    else:
        tracks, sizes = templates(records(args.trace, args.steps), req)
        paths = select(tracks, args.clients, args.steps)
    (root / "paths.json").write_bytes(encode(paths))
    (root / "frame-sizes.json").write_bytes(encode(sizes))
    slot_ids = {
        i * 10000 + f
        for i, steps in paths.items()
        for step in steps
        for f in step["Images"]
    }
    (root / "requested.json").write_bytes(
        encode({i: sizes[i % 10000] for i in sorted(slot_ids)})
    )
    seen = set()
    for key in slot_ids:
        image = (
            (args.variants / str(key)).read_bytes() if args.variants else fixture(key)
        )
        digest = hashlib.sha256(image).digest()
        if digest in seen:
            raise ValueError(f"Repeated image at slot {key}")
        seen.add(digest)
        (frames / str(key)).write_bytes(image)
    make_cleaning(req, args.clean_text)
    print(f"{len(tracks)} sessions, {len(paths)} paths, {len(seen)} unique images")


if __name__ == "__main__":
    main()
