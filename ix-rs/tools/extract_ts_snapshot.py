#!/usr/bin/env python3
"""Extract the TypeScript entity oracle from upstream's parse snapshot.

Reads `parseFile.test.ts.snap` (vitest snapshot of parsing the frozen
fixture `core-ingestion/test-fixtures/typescript/sample-command.ts`) and
emits the snapshot's `entities` array as TSV:
kind <TAB> name <TAB> lineStart <TAB> lineEnd <TAB> container (or '-')

The `ix-parse` render-parity test compares its own extraction of the same
fixture file against this TSV. The file entity is included here and
excluded by the test (upstream counts its lineEnd differently).

Upstream: https://github.com/ix-infrastructure/Ix @ 80c278e1 (Apache-2.0)

Usage: python3 extract_ts_snapshot.py <ix-upstream-clone> <output-tsv>
"""
import re
import sys
from pathlib import Path


def main() -> None:
    upstream = Path(sys.argv[1])
    snap = (
        upstream
        / "core-ingestion/src/__tests__/__snapshots__/parseFile.test.ts.snap"
    ).read_text(encoding="utf-8")

    block_start = snap.index("snapshots a TypeScript command module")
    entities_start = snap.index('"entities": [', block_start)
    entities_end = snap.index('"relationships": [', entities_start)
    section = snap[entities_start:entities_end]

    rows = []
    for obj in re.finditer(r"\{[^{}]*\}", section):
        text = obj.group(0)
        kind = re.search(r'"kind": "([^"]+)"', text)
        name = re.search(r'"name": "([^"]+)"', text)
        line_start = re.search(r'"lineStart": (\d+)', text)
        line_end = re.search(r'"lineEnd": (\d+)', text)
        container = re.search(r'"container": "([^"]+)"', text)
        if not (kind and name and line_start and line_end):
            continue
        rows.append(
            "\t".join(
                [
                    kind.group(1),
                    name.group(1),
                    line_start.group(1),
                    line_end.group(1),
                    container.group(1) if container else "-",
                ]
            )
        )

    out = Path(sys.argv[2])
    out.write_text("\n".join(rows) + "\n", encoding="utf-8")
    print(f"{out}: {len(rows)} entities")


if __name__ == "__main__":
    main()
