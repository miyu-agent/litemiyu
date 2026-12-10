#!/usr/bin/env python3
"""造 `crates/lm2-net/src/gzip/testdata/` 里的 gzip 样本（2026-12-01 帮手一百一十八）：自己写的解压（`lm2_net::Gunzip`）拿它们和
Python 的 `zlib` 对拍。

重新生成：在仓库根目录跑 `python3 -I tools/gzip_samples.py`（会先删掉 testdata 里的 `.gz` 再写；同一个 Python 的 zlib 每次写出来
一样，换了 zlib 的版本压出来的字节可能不同，测试照样过：测试只看解出来的和原文一样）。

原文不进仓库（测试照同样的办法现造）：
- `catalog`：`crates/lm2-core/src/catalog/testdata/models-dev-trimmed.json`（裁过的真目录）；
- `text`：三百行带中文、表情的字，最后以表情结尾（写法见 [`text`]，测试里有一份一样的）；
- `random`：xorshift64 造的 3000 个字节（种子见 [`RANDOM_SEED`]）；
- `empty`：空的；
- `far`：一万个随机字节、两万一千个规律的字、再同样的一万个随机字节（第二段要回看三万多字节）。

每份原文照几种写法压：0、1、6、9 级（默认策略、窗口 15 位），6 级的 `Z_FIXED`（只用固定码表）、`Z_HUFFMAN_ONLY`、`Z_RLE`，
9 级窗口 9 位、12 位；`far` 只压 1、6、9 级。另有一份 `text-flags.gz`：头里带 `FEXTRA`、`FNAME`、`FCOMMENT`、`FHCRC`。
文件名是 `<原文>-<写法>.gz`。合计不超过 300 kB（脚本最后核对）。
"""

import os
import struct
import sys
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "crates", "lm2-net", "src", "gzip", "testdata")
CATALOG = os.path.join(ROOT, "crates", "lm2-core", "src", "catalog", "testdata", "models-dev-trimmed.json")
RANDOM_SEED = 0x9E3779B97F4A7C15
FAR_SEED = 1234567
MASK = (1 << 64) - 1
LIMIT = 300 * 1024


def xorshift(seed, n):
    x = seed
    out = bytearray()
    for _ in range(n):
        x ^= (x << 13) & MASK
        x ^= x >> 7
        x ^= (x << 17) & MASK
        out.append(x & 0xFF)
    return bytes(out)


def text():
    lines = [f"第{i}行：模型目录 catalog 😀 {i * 7919 % 1000}" for i in range(300)]
    return ("\n".join(lines) + "\n结尾😀").encode()


def far():
    block = xorshift(FAR_SEED, 10000)
    filler = bytes(b"abcdefghij"[(i * 7) % 10] for i in range(21000))
    return block + filler + block


def gzip(data, level=6, strategy=zlib.Z_DEFAULT_STRATEGY, wbits=15):
    c = zlib.compressobj(level, zlib.DEFLATED, 16 + wbits, 9, strategy)
    return c.compress(data) + c.flush()


def flagged(data):
    """头里带上 FEXTRA、FNAME、FCOMMENT、FHCRC 的一段 gzip。"""
    c = zlib.compressobj(6, zlib.DEFLATED, -15)
    body = c.compress(data) + c.flush()
    head = bytes([0x1F, 0x8B, 8, 0x02 | 0x04 | 0x08 | 0x10]) + struct.pack("<I", 0) + bytes([0, 255])
    head += struct.pack("<H", 4) + b"ab\x00c"
    head += "名字.txt".encode() + b"\x00" + b"comment \xff\x00"
    head += struct.pack("<H", zlib.crc32(head) & 0xFFFF)
    return head + body + struct.pack("<II", zlib.crc32(data), len(data) & 0xFFFFFFFF)


def main():
    os.makedirs(OUT, exist_ok=True)
    for name in sorted(os.listdir(OUT)):
        if name.endswith(".gz"):
            os.remove(os.path.join(OUT, name))
    with open(CATALOG, "rb") as f:
        catalog = f.read()
    corpora = {
        "catalog": catalog,
        "text": text(),
        "random": xorshift(RANDOM_SEED, 3000),
        "empty": b"",
    }
    ways = {
        "l0": dict(level=0),
        "l1": dict(level=1),
        "l6": dict(level=6),
        "l9": dict(level=9),
        "fixed": dict(level=6, strategy=zlib.Z_FIXED),
        "huffman": dict(level=6, strategy=zlib.Z_HUFFMAN_ONLY),
        "rle": dict(level=6, strategy=zlib.Z_RLE),
        "w9": dict(level=9, wbits=9),
        "w12": dict(level=9, wbits=12),
    }
    samples = {}
    for corpus, data in corpora.items():
        for way, args in ways.items():
            samples[f"{corpus}-{way}.gz"] = gzip(data, **args)
    for way in ["l1", "l6", "l9"]:
        samples[f"far-{way}.gz"] = gzip(far(), **ways[way])
    samples["text-flags.gz"] = flagged(text())
    total = 0
    for name, data in samples.items():
        with open(os.path.join(OUT, name), "wb") as f:
            f.write(data)
        total += len(data)
    print(f"{len(samples)} 份，合计 {total} 字节")
    if total > LIMIT:
        sys.exit(f"超过 {LIMIT} 字节")


if __name__ == "__main__":
    main()
