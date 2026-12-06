#!/usr/bin/env python3
"""Mechanically port tree-sitter query definitions from upstream Ix.

The per-language query sets in upstream `core-ingestion/src/queries.ts` are
data (S-expression strings in template literals), not code. This script
extracts three of them byte-for-byte (modulo template-literal unescaping)
into `.scm` files for the Rust `ix-parse` crate. No query is edited by hand;
re-run this script to re-port.

Upstream: https://github.com/ix-infrastructure/Ix @ 80c278e1
Source:    core-ingestion/src/queries.ts (Apache-2.0, (c) 2026 Ix
           Infrastructure Inc. -- see ../LICENSE and ../NOTICE)

Usage: python3 extract_queries.py <ix-upstream-clone> <output-dir>
"""
import re
import sys
from pathlib import Path

WANTED = {
    "RUST_QUERIES": "rust",
    "PYTHON_QUERIES": "python",
    "TYPESCRIPT_QUERIES": "typescript",
}

HEADER = """; Ported mechanically from Ix core-ingestion src/queries.ts
; ({const} -- Apache-2.0, Copyright 2026 Ix Infrastructure Inc.)
; Extraction: tools/extract_queries.py -- do not hand-edit; re-run the tool.
; Upstream commit: 80c278e194a457a9c6730fe9d895f4c8f8fa4591

"""


def extract_template(src: str, const_name: str) -> str:
    """Return the unescaped contents of `export const <name> = `...`;`."""
    m = re.search(r"export const " + const_name + r" = `", src)
    if not m:
        raise SystemExit(f"{const_name} not found")
    i = m.end()
    out = []
    while i < len(src):
        c = src[i]
        if c == "\\" and i + 1 < len(src):
            nxt = src[i + 1]
            if nxt in ("`", "\\", "$"):
                out.append(nxt)
                i += 2
                continue
            # Any other escape would change meaning under JS template
            # semantics; refuse rather than guess.
            raise SystemExit(f"unhandled escape \\{nxt} in {const_name}")
        if c == "`":
            return "".join(out)
        out.append(c)
        i += 1
    raise SystemExit(f"unterminated template literal for {const_name}")


def main() -> None:
    upstream = Path(sys.argv[1])
    outdir = Path(sys.argv[2])
    src = (upstream / "core-ingestion/src/queries.ts").read_text(encoding="utf-8")
    outdir.mkdir(parents=True, exist_ok=True)
    for const_name, lang in WANTED.items():
        body = extract_template(src, const_name)
        path = outdir / f"{lang}.scm"
        path.write_text(HEADER.format(const=const_name) + body, encoding="utf-8")
        print(f"{path}: {len(body)} chars of query data")


if __name__ == "__main__":
    main()
