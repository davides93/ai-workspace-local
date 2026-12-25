#!/usr/bin/env bash
# Verifies that every non-local `uses:` entry in `.github/workflows/*.yml` (and `*.yaml`) is
# pinned to a full 40-character lowercase hexadecimal commit SHA.
#
# Usage:
#   scripts/ci/check-workflow-pins.sh                  # scans .github/workflows/*.{yml,yaml}
#   scripts/ci/check-workflow-pins.sh path/to/file.yml # scans specific workflow file(s)
#   scripts/ci/check-workflow-pins.sh --self-test      # runs built-in pass/fail self-tests
set -euo pipefail

run_check() {
  python3 - "$@" <<'PY'
import glob
import os
import re
import sys

# Matches a standard YAML mapping line with `uses:` (either `- uses:` or `uses:`)
# or a flow mapping containing `uses:`.
USES_LINE_RE = re.compile(r"^\s*(?:-\s+)?uses:\s*(.+?)\s*$")
FLOW_USES_RE = re.compile(r"(?:^|[{,])\s*uses:\s*([^,}\s#]+)")
BLOCK_SCALAR_RE = re.compile(r"^\s*(?:-\s+)?[^#\s][^:]*:\s*[|>][0-9+-]*\s*(?:#.*)?$")
PINNED_SHA_RE = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}$")


def strip_comment_and_quotes(raw: str) -> str:
    val = raw.strip()
    if not val:
        return ""
    if val[0] in ("'", '"'):
        q = val[0]
        end = val.find(q, 1)
        if end != -1:
            return val[1:end].strip()
    # Strip trailing YAML comment (preceded by whitespace)
    val = re.split(r"\s+#", val, maxsplit=1)[0].strip()
    return val.strip("'\"")


def scan_file(path: str):
    errors = []
    pinned = 0
    local = 0
    in_block_indent = None

    with open(path, "r", encoding="utf-8") as fh:
        for lineno, raw_line in enumerate(fh, 1):
            line = raw_line.rstrip("\r\n")
            stripped = line.lstrip(" ")
            indent = len(line) - len(stripped)

            if in_block_indent is not None:
                if stripped == "" or indent > in_block_indent:
                    continue
                in_block_indent = None

            if not stripped or stripped.startswith("#"):
                continue

            if BLOCK_SCALAR_RE.match(line):
                in_block_indent = indent
                continue

            ref = None
            m = USES_LINE_RE.match(line)
            if m:
                ref = strip_comment_and_quotes(m.group(1))
            elif "{" in line and "uses:" in line:
                # Strip trailing comment outside quotes heuristically for flow mappings
                code_part = re.split(r"\s+#", line, maxsplit=1)[0]
                fm = FLOW_USES_RE.search(code_part)
                if fm:
                    ref = fm.group(1).strip("'\"")

            if ref is None:
                continue

            if ref.startswith("./"):
                local += 1
            elif PINNED_SHA_RE.match(ref):
                pinned += 1
            else:
                errors.append((path, lineno, ref))

    return pinned, local, errors


def main(argv):
    if argv:
        files = argv
    else:
        files = sorted(
            glob.glob(".github/workflows/*.yml") + glob.glob(".github/workflows/*.yaml")
        )

    if not files:
        print("check-workflow-pins: no workflow files found", file=sys.stderr)
        return 1

    total_pinned = 0
    total_local = 0
    all_errors = []

    for path in files:
        if not os.path.isfile(path):
            print(f"check-workflow-pins: file not found: {path}", file=sys.stderr)
            return 1
        p, l, errs = scan_file(path)
        total_pinned += p
        total_local += l
        all_errors.extend(errs)

    if all_errors:
        print(
            "Error: found unpinned external GitHub Actions references. "
            "Pin every non-local `uses:` entry to a 40-character lowercase hex commit SHA "
            "(e.g. `actions/checkout@<40-char-sha> # v7`):",
            file=sys.stderr,
        )
        for path, lineno, ref in all_errors:
            print(f"  {path}:{lineno}: {ref}", file=sys.stderr)
        return 1

    print(
        f"OK: {total_pinned} external action reference(s) pinned to 40-char commit SHAs "
        f"({total_local} local reference(s) skipped) across {len(files)} workflow file(s)."
    )
    return 0


sys.exit(main(sys.argv[1:]))
PY
}

self_test() {
  local tmpdir
  tmpdir="$(mktemp -d)"
  self_test_tmpdir="$tmpdir"
  trap '[ -n "${self_test_tmpdir:-}" ] && rm -rf -- "$self_test_tmpdir"' EXIT

  cat >"$tmpdir/good.yml" <<'YAML'
name: Good
on: pull_request
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7
      - name: Quoted SHA
        uses: "dtolnay/rust-toolchain@e3de266d830a87de7ef0d2a8fd0427848d6e58f1" # stable
      - name: Run script mentioning uses
        run: |
          echo "uses: actions/checkout@v7"
  local-call:
    uses: ./.github/workflows/docker.yml
YAML

  cat >"$tmpdir/bad-tag.yml" <<'YAML'
name: Bad Tag
on: pull_request
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
YAML

  cat >"$tmpdir/bad-upper.yml" <<'YAML'
name: Bad Uppercase SHA
on: pull_request
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3D3C42E5AAC5BA805825DA76410C181273BA90B1 # v7
YAML

  cat >"$tmpdir/bad-short.yml" <<'YAML'
name: Bad Short SHA
on: pull_request
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5 # v7
YAML

  run_check "$tmpdir/good.yml" >/dev/null
  if run_check "$tmpdir/bad-tag.yml" >/dev/null 2>&1; then
    echo "FAIL: expected bad-tag.yml to fail" >&2
    exit 1
  fi
  if run_check "$tmpdir/bad-upper.yml" >/dev/null 2>&1; then
    echo "FAIL: expected bad-upper.yml to fail" >&2
    exit 1
  fi
  if run_check "$tmpdir/bad-short.yml" >/dev/null 2>&1; then
    echo "FAIL: expected bad-short.yml to fail" >&2
    exit 1
  fi
  echo "check-workflow-pins self-test: OK"
}

if [[ "${1:-}" == "--self-test" ]]; then
  self_test
else
  run_check "$@"
fi
