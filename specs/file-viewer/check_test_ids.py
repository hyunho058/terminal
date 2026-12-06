#!/usr/bin/env python3
"""Gate-1 check (loop.md lesson L2): every non-manual sub-requirement R1-R12 of
specs/file-viewer/spec.md has a test function named `rN_M_...` that this feature
added, either in a new file or as an added line in a changed file.

Exit 0 when none is missing, 1 otherwise. Run from the repository root.
R10.5 (binary size) is measured by Gate 2, not tested, so it is skipped.
"""
import re
import subprocess
import sys

SPEC = "specs/file-viewer/spec.md"
FILES = [
    "crates/term-core/tests/file_path_at.rs", "crates/term-core/src/links.rs",
    "crates/app/tests/file_click.rs", "crates/app/tests/file_doc.rs",
    "crates/app/tests/file_highlight.rs", "crates/app/tests/file_viewer.rs",
    "crates/app/tests/wiring.rs", "crates/app/src/hyperlink.rs",
    "crates/app/src/input.rs", "crates/app/src/file_doc.rs",
    "crates/app/src/highlight.rs", "crates/app/src/viewer.rs",
    "crates/app/src/terminal_app.rs", "crates/renderer/tests/file_view_frame.rs",
    "crates/renderer/src/file_view_layer.rs", "crates/renderer/src/file_view_model.rs",
    "crates/renderer/src/link_layer.rs",
]
BASE = "d9c9808"  # the commit the feature branched from


def added_text() -> str:
    diff = subprocess.run(["git", "diff", "-U0", BASE, "--", *FILES],
                          capture_output=True, text=True, check=True).stdout
    text = "\n".join(l for l in diff.splitlines() if l.startswith("+"))
    for f in FILES:
        tracked = subprocess.run(["git", "ls-files", "--error-unmatch", f],
                                 capture_output=True).returncode == 0
        if not tracked:
            with open(f, encoding="utf-8") as fh:
                text += "\n" + fh.read()
    return text


def main() -> int:
    spec = open(SPEC, encoding="utf-8").read()
    subs = re.findall(r"^#### (R(?:[1-9]|1[0-2])\.\d+):(.*)$", spec, re.M)
    ids = [i for i, head in subs if "(manual)" not in head and i != "R10.5"]
    text = added_text()
    missing = [i for i in ids
               if not re.search(r"fn " + i.lower().replace(".", "_") + r"(_|\()", text)]
    print(f"checked {len(ids)} sub-requirements; missing: {missing or 'none'}")
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main())
