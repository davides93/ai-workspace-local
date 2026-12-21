#!/usr/bin/env bash
# Verifies that every external `FROM` directive in tracked Dockerfiles is pinned to a
# 64-character lowercase hexadecimal `@sha256:` digest.
#
# Usage:
#   scripts/ci/check-dockerfile-pins.sh                      # scans tracked Dockerfiles in git
#   scripts/ci/check-dockerfile-pins.sh path/to/Dockerfile   # scans specific Dockerfile(s)
#   scripts/ci/check-dockerfile-pins.sh --self-test          # runs built-in pass/fail self-tests
set -euo pipefail

run_check() {
  python3 - "$@" <<'PY'
import os
import re
import subprocess
import sys

# Matches an external image reference pinned to a 64-character lowercase hex sha256 digest,
# with an optional registry host[:port] and optional human-readable :tag.
PINNED_IMAGE_RE = re.compile(
    r"^[A-Za-z0-9._-]+(?::[0-9]+)?(?:/[A-Za-z0-9._-]+)*(?::[A-Za-z0-9_][A-Za-z0-9_.-]{0,127})?@sha256:[0-9a-f]{64}$"
)
ESCAPE_DIRECTIVE_RE = re.compile(r"^\s*#\s*escape\s*=\s*([\\`])\s*$", re.IGNORECASE)
FROM_RE = re.compile(r"^\s*FROM\s+(.+?)\s*$", re.IGNORECASE)


def is_dockerfile_name(path: str) -> bool:
    base = os.path.basename(path).lower()
    return base == "dockerfile" or base.startswith("dockerfile.") or base.endswith(".dockerfile")


def discover_tracked_dockerfiles():
    try:
        out = subprocess.check_output(["git", "ls-files", "-z"], stderr=subprocess.DEVNULL)
        paths = [p for p in out.decode("utf-8").split("\0") if p and is_dockerfile_name(p)]
        return sorted(paths)
    except Exception:
        found = []
        for root, dirs, files in os.walk("."):
            dirs[:] = [d for d in dirs if d not in (".git", "target", "node_modules")]
            for name in files:
                if is_dockerfile_name(name):
                    rel = os.path.relpath(os.path.join(root, name), ".")
                    found.append(rel)
        return sorted(found)


def iter_logical_lines(path: str):
    escape_char = "\\"
    allow_directives = True
    buf = ""
    start_lineno = None

    with open(path, "r", encoding="utf-8") as fh:
        for lineno, raw_line in enumerate(fh, 1):
            line = raw_line.rstrip("\r\n")
            stripped = line.strip()

            if buf == "":
                if allow_directives:
                    m = ESCAPE_DIRECTIVE_RE.match(line)
                    if m:
                        escape_char = m.group(1)
                        continue
                    if stripped.startswith("#"):
                        continue
                    if stripped != "":
                        allow_directives = False

                if not stripped or stripped.startswith("#"):
                    continue
                start_lineno = lineno
            else:
                if stripped.startswith("#"):
                    continue

            if line.rstrip().endswith(escape_char):
                part = line.rstrip()[:-1]
                buf = (buf + " " + part.strip()).strip()
                continue

            full_line = (buf + " " + line.strip()).strip() if buf else line
            yield start_lineno, full_line
            buf = ""
            start_lineno = None

    if buf:
        yield start_lineno, buf


def scan_file(path: str):
    errors = []
    pinned = 0
    skipped = 0
    defined_stages = set()

    for lineno, line in iter_logical_lines(path):
        m = FROM_RE.match(line)
        if not m:
            continue

        tokens = m.group(1).split()
        idx = 0
        while idx < len(tokens) and tokens[idx].startswith("--"):
            idx += 1

        if idx >= len(tokens):
            errors.append((path, lineno, line.strip()))
            continue

        image = tokens[idx]
        stage_alias = None
        if idx + 2 < len(tokens) and tokens[idx + 1].lower() == "as":
            stage_alias = tokens[idx + 2].lower()

        image_lower = image.lower()
        if image_lower == "scratch" or image_lower in defined_stages:
            skipped += 1
        elif PINNED_IMAGE_RE.match(image):
            pinned += 1
        else:
            errors.append((path, lineno, image))

        if stage_alias:
            defined_stages.add(stage_alias)

    return pinned, skipped, errors


def main(argv):
    files = argv if argv else discover_tracked_dockerfiles()

    if not files:
        print("check-dockerfile-pins: no Dockerfiles found", file=sys.stderr)
        return 1

    total_pinned = 0
    total_skipped = 0
    all_errors = []

    for path in files:
        if not os.path.isfile(path):
            print(f"check-dockerfile-pins: file not found: {path}", file=sys.stderr)
            return 1
        p, s, errs = scan_file(path)
        total_pinned += p
        total_skipped += s
        all_errors.extend(errs)

    if all_errors:
        print(
            "Error: found unpinned external Dockerfile FROM base image references. "
            "Pin every external `FROM` directive to a 64-character lowercase hex `@sha256:` digest "
            "(e.g. `FROM debian:bookworm-slim@sha256:<64-char-hex>`):",
            file=sys.stderr,
        )
        for path, lineno, ref in all_errors:
            print(f"  {path}:{lineno}: {ref}", file=sys.stderr)
        return 1

    print(
        f"OK: {total_pinned} external FROM reference(s) pinned to 64-char sha256 digests "
        f"({total_skipped} local stage/scratch reference(s) skipped) across {len(files)} Dockerfile(s)."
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

  cat >"$tmpdir/good.Dockerfile" <<'DOCKERFILE'
# Comment mentioning FROM alpine:latest
FROM node:22-bookworm-slim@sha256:c88745c2d38bc82ba20d2bdfdb18423b1d2b8968dbcfc6dbae140044ed14b31e AS ui
FROM --platform=$BUILDPLATFORM \
  debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS base
FROM ghcr.io/example/tool@sha256:1308c6c67cdc495e5ac02c7d6f650e6a406d152d7b1a15062b5a1d4d708c416c AS tool
FROM ui AS ui-copy
FROM base
FROM scratch
DOCKERFILE

  cat >"$tmpdir/bad-tag.Dockerfile" <<'DOCKERFILE'
FROM debian:bookworm-slim
DOCKERFILE

  cat >"$tmpdir/bad-platform-tag.Dockerfile" <<'DOCKERFILE'
FROM --platform=linux/amd64 debian:bookworm-slim AS runtime
DOCKERFILE

  cat >"$tmpdir/bad-short.Dockerfile" <<'DOCKERFILE'
FROM debian:bookworm-slim@sha256:8fc23199a66929a3
DOCKERFILE

  cat >"$tmpdir/bad-upper.Dockerfile" <<'DOCKERFILE'
FROM debian:bookworm-slim@sha256:8FC23199A66929A35C183C2592C022CD5A99F07FD512FC0E1B9CEE4B7329FE2C
DOCKERFILE

  cat >"$tmpdir/bad-bare.Dockerfile" <<'DOCKERFILE'
FROM alpine
DOCKERFILE

  run_check "$tmpdir/good.Dockerfile" >/dev/null
  for bad in bad-tag bad-platform-tag bad-short bad-upper bad-bare; do
    if run_check "$tmpdir/$bad.Dockerfile" >/dev/null 2>&1; then
      echo "FAIL: expected $bad.Dockerfile to fail" >&2
      exit 1
    fi
  done

  echo "check-dockerfile-pins self-test: OK"
}

if [[ "${1:-}" == "--self-test" ]]; then
  self_test
else
  run_check "$@"
fi
