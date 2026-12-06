#!/usr/bin/env python3
"""Extract the `--format llm` byte oracles from upstream's render-parity
vitest snapshot (ix-cli/src/cli/__tests__/__snapshots__/render-parity.test.ts.snap,
pinned commit 80c278e1) into per-case fixture files for ix-render's parity
harness.

On-disk format (verified byte-wise): each entry is
    exports[`KEY`] = `<NL>"<BODY>"<NL>`;
with real newlines, plain (unescaped) inner quotes, and no backslash
escapes anywhere in the file (asserted below — the tool refuses to guess
if that ever changes). <BODY> is the captured console output exactly:
the lines the renderer printed, joined with "\\n".

Output: crates/ix-render/tests/fixtures/render/<case>.txt (exact bytes)
plus manifest.tsv: case_id <TAB> snapshot_key.
"""
from pathlib import Path

SNAP = Path(__file__).resolve().parents[2] / (
    "ix-upstream/ix-cli/src/cli/__tests__/__snapshots__/render-parity.test.ts.snap"
)
OUT = Path(__file__).resolve().parents[1] / "crates/ix-render/tests/fixtures/render"


def parse_snapshot(text: str):
    """Yield (key, body) for every exports[`key`] entry."""
    entries = []
    i = 0
    marker = "exports[`"
    while True:
        j = text.find(marker, i)
        if j < 0:
            return entries
        k = text.find("`]", j)
        key = text[j + len(marker):k]
        p = text.find("`", k + 2)  # opening backtick of the value
        if p < 0:
            raise SystemExit(f"no value backtick for key {key!r}")
        p += 1
        if p < len(text) and text[p] == "\n":
            p += 1
        if text[p] != '"':
            raise SystemExit(f"value for key {key!r} does not open with a quote")
        p += 1
        end = text.find("`;", p)
        if end < 0:
            raise SystemExit(f"no trailer for key {key!r}")
        seg = text[p:end]
        if seg.endswith("\n"):
            seg = seg[:-1]
        if not seg.endswith('"'):
            raise SystemExit(f"value for key {key!r} does not close with a quote")
        body = seg[:-1]
        if "\\" in body:
            raise SystemExit(f"backslash in body of {key!r}: escapes not handled")
        entries.append((key, body))
        i = end + 2


def case_id(key: str) -> str | None:
    """Map a snapshot key to a fixture case id, or None if not an llm case."""
    if "--format llm >" in key:
        tail = key.rsplit(">", 1)[1].strip()  # e.g. "formatNodes 1"
        name, num = tail.rsplit(" ", 1)
        return f"{name}_{num}"
    if "applies --fields to llm rows" in key:
        num = key.rsplit(" ", 1)[1]
        return f"fields_{num}"
    return None


def main() -> None:
    text = SNAP.read_text(encoding="utf-8")
    entries = parse_snapshot(text)
    OUT.mkdir(parents=True, exist_ok=True)
    rows = []
    for key, value in entries:
        cid = case_id(key)
        if cid is None:
            continue
        (OUT / f"{cid}.txt").write_bytes(value.encode("utf-8"))
        rows.append((cid, key))
    with open(OUT / "manifest.tsv", "w", encoding="utf-8") as fh:
        for cid, key in sorted(rows):
            fh.write(f"{cid}\t{key}\n")
    print(f"extracted {len(rows)} llm cases from {len(entries)} snapshot entries")
    for cid, _ in sorted(rows):
        print(f"  {cid}")


if __name__ == "__main__":
    main()
