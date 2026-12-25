#!/usr/bin/env bash
# Verifies that every non-reusable job in `.github/workflows/*.yml` (and `*.yaml`)
# declares a positive integer `timeout-minutes`, while skipping reusable workflow
# caller jobs that use job-level `uses:`.
#
# Usage:
#   scripts/ci/check-workflow-timeouts.sh                  # scans .github/workflows/*.{yml,yaml}
#   scripts/ci/check-workflow-timeouts.sh path/to/file.yml # scans specific workflow file(s)
#   scripts/ci/check-workflow-timeouts.sh --self-test      # runs built-in pass/fail self-tests
set -euo pipefail

run_check() {
  python3 - "$@" <<'PY'
import glob
import os
import re
import sys

try:
    if os.environ.get("AIW_NO_PYYAML") == "1":
        yaml = None
    else:
        import yaml  # type: ignore
except ImportError:
    yaml = None

BLOCK_SCALAR_RE = re.compile(r"^\s*(?:-\s+)?[^#\s][^:]*:\s*[|>][0-9+-]*\s*(?:#.*)?$")
MAPPING_KEY_RE = re.compile(r"^([A-Za-z0-9_.-]+|\"[^\"]+\"|'[^']+')\s*:(.*)$")
POSITIVE_INT_RE = re.compile(r"^[1-9][0-9]*$")


def strip_inline_comment(raw: str) -> str:
    val = raw.strip()
    if not val:
        return ""
    if val[0] in ("'", '"'):
        return val
    return re.split(r"\s+#", val, maxsplit=1)[0].strip()


def unquote_key(key: str) -> str:
    if len(key) >= 2 and key[0] == key[-1] and key[0] in ("'", '"'):
        return key[1:-1]
    return key


def parse_flow_mapping(text: str):
    inner = text.strip()
    if not (inner.startswith("{") and "}" in inner):
        return None
    inner = inner[1 : inner.rfind("}")]
    result = {}
    for part in inner.split(","):
        part = part.strip()
        if not part or ":" not in part:
            continue
        k, v = part.split(":", 1)
        result[unquote_key(k.strip())] = strip_inline_comment(v)
    return result


def scan_file_pyyaml(path: str):
    errors = []
    timed = 0
    reusable = 0

    try:
        with open(path, "r", encoding="utf-8") as fh:
            doc = yaml.safe_load(fh)
    except Exception as exc:
        return 0, 0, [(path, "<workflow>", f"failed to parse YAML: {exc}")]

    if not isinstance(doc, dict):
        return 0, 0, [(path, "<workflow>", "workflow root is not a YAML mapping")]

    jobs = doc.get("jobs")
    if not isinstance(jobs, dict) or not jobs:
        return 0, 0, [(path, "<workflow>", "workflow has no `jobs` mapping")]

    for job_id, job_cfg in jobs.items():
        job_name = str(job_id)
        if not isinstance(job_cfg, dict):
            errors.append((path, job_name, "job definition is not a YAML mapping"))
            continue

        if "uses" in job_cfg:
            reusable += 1
            continue

        if "timeout-minutes" not in job_cfg:
            errors.append((path, job_name, "missing `timeout-minutes`"))
            continue

        val = job_cfg["timeout-minutes"]
        if isinstance(val, int) and not isinstance(val, bool) and val > 0:
            timed += 1
        else:
            errors.append(
                (
                    path,
                    job_name,
                    f"`timeout-minutes` must be a positive integer (got {val!r})",
                )
            )

    return timed, reusable, errors


def scan_file_stdlib(path: str):
    errors = []
    timed = 0
    reusable = 0

    with open(path, "r", encoding="utf-8") as fh:
        lines = fh.readlines()

    in_jobs = False
    jobs_indent = None
    job_indent = None
    in_block_indent = None

    jobs = []  # list of (job_id, props_dict)
    current_job = None
    current_props = None
    current_prop_indent = None

    for raw_line in lines:
        line = raw_line.rstrip("\r\n")
        stripped = line.lstrip(" ")
        indent = len(line) - len(stripped)

        if in_block_indent is not None:
            if stripped == "" or indent > in_block_indent:
                continue
            in_block_indent = None

        if not stripped or stripped.startswith("#"):
            continue

        if not in_jobs:
            m = MAPPING_KEY_RE.match(stripped)
            if indent == 0 and m and unquote_key(m.group(1)) == "jobs":
                in_jobs = True
                jobs_indent = indent
                continue
            if BLOCK_SCALAR_RE.match(line):
                in_block_indent = indent
            continue

        # Exiting top-level `jobs:` section when returning to indent <= jobs_indent
        if indent <= jobs_indent:
            break

        if job_indent is None:
            job_indent = indent

        if indent == job_indent:
            m = MAPPING_KEY_RE.match(stripped)
            if m:
                current_job = unquote_key(m.group(1))
                rest = strip_inline_comment(m.group(2))
                flow = parse_flow_mapping(rest) if rest.startswith("{") else None
                current_props = flow if flow is not None else {}
                current_prop_indent = None
                jobs.append((current_job, current_props))
            continue

        if current_job is not None and indent > job_indent:
            if current_prop_indent is None:
                current_prop_indent = indent

            if indent == current_prop_indent:
                m = MAPPING_KEY_RE.match(stripped)
                if m:
                    key = unquote_key(m.group(1))
                    rest = m.group(2)
                    if BLOCK_SCALAR_RE.match(line):
                        in_block_indent = indent
                        current_props[key] = "<block>"
                    else:
                        current_props[key] = strip_inline_comment(rest)
                continue

            if BLOCK_SCALAR_RE.match(line):
                in_block_indent = indent

    if not jobs:
        return 0, 0, [(path, "<workflow>", "workflow has no `jobs` mapping")]

    for job_id, props in jobs:
        if "uses" in props:
            reusable += 1
            continue

        if "timeout-minutes" not in props:
            errors.append((path, job_id, "missing `timeout-minutes`"))
            continue

        raw_val = props["timeout-minutes"]
        if POSITIVE_INT_RE.match(raw_val):
            timed += 1
        else:
            errors.append(
                (
                    path,
                    job_id,
                    f"`timeout-minutes` must be a positive integer (got {raw_val!r})",
                )
            )

    return timed, reusable, errors


def scan_file(path: str):
    if yaml is not None:
        return scan_file_pyyaml(path)
    return scan_file_stdlib(path)


def main(argv):
    if argv:
        files = argv
    else:
        files = sorted(
            glob.glob(".github/workflows/*.yml") + glob.glob(".github/workflows/*.yaml")
        )

    if not files:
        print("check-workflow-timeouts: no workflow files found", file=sys.stderr)
        return 1

    total_timed = 0
    total_reusable = 0
    all_errors = []

    for path in files:
        if not os.path.isfile(path):
            print(f"check-workflow-timeouts: file not found: {path}", file=sys.stderr)
            return 1
        t, r, errs = scan_file(path)
        total_timed += t
        total_reusable += r
        all_errors.extend(errs)

    if all_errors:
        print(
            "Error: found GitHub Actions jobs without a valid positive integer `timeout-minutes`:",
            file=sys.stderr,
        )
        for path, job_id, reason in all_errors:
            print(f"  {path}: job '{job_id}': {reason}", file=sys.stderr)
        return 1

    print(
        f"OK: {total_timed} non-reusable job(s) declare positive integer timeout-minutes "
        f"({total_reusable} reusable workflow call(s) skipped) across {len(files)} workflow file(s)."
    )
    return 0


sys.exit(main(sys.argv[1:]))
PY
}

run_self_test_suite() {
  local tmpdir="$1"
  local out

  run_check "$tmpdir/good.yml" >/dev/null

  for bad_case in \
    "missing.yml:build" \
    "step-only.yml:step-only-job" \
    "zero.yml:zero-job" \
    "negative.yml:neg-job" \
    "float.yml:float-job" \
    "bool.yml:bool-job" \
    "string.yml:str-job"
  do
    local file="${bad_case%%:*}"
    local job="${bad_case##*:}"
    if out="$(run_check "$tmpdir/$file" 2>&1)"; then
      echo "FAIL: expected $file to fail" >&2
      exit 1
    fi
    if [[ "$out" != *"$file"* ]] || [[ "$out" != *"$job"* ]]; then
      echo "FAIL: expected output for $file to mention both '$file' and '$job', got:" >&2
      echo "$out" >&2
      exit 1
    fi
  done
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
    timeout-minutes: 15 # inline comment
    steps:
      - name: Step with timeout and block scalar
        timeout-minutes: 5
        run: |
          echo "timeout-minutes: 99"
  reusable-call:
    uses: ./.github/workflows/docker.yml
    with:
      tag: v1.0.0
YAML

  cat >"$tmpdir/missing.yml" <<'YAML'
name: Missing Timeout
on: pull_request
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - run: echo ok
YAML

  cat >"$tmpdir/step-only.yml" <<'YAML'
name: Step Only Timeout
on: pull_request
jobs:
  step-only-job:
    runs-on: ubuntu-latest
    steps:
      - name: Step timeout does not count as job timeout
        timeout-minutes: 10
        run: |
          timeout-minutes: 20
YAML

  cat >"$tmpdir/zero.yml" <<'YAML'
name: Zero Timeout
on: pull_request
jobs:
  zero-job:
    runs-on: ubuntu-latest
    timeout-minutes: 0
    steps:
      - run: echo ok
YAML

  cat >"$tmpdir/negative.yml" <<'YAML'
name: Negative Timeout
on: pull_request
jobs:
  neg-job:
    runs-on: ubuntu-latest
    timeout-minutes: -5
    steps:
      - run: echo ok
YAML

  cat >"$tmpdir/float.yml" <<'YAML'
name: Float Timeout
on: pull_request
jobs:
  float-job:
    runs-on: ubuntu-latest
    timeout-minutes: 10.5
    steps:
      - run: echo ok
YAML

  cat >"$tmpdir/bool.yml" <<'YAML'
name: Bool Timeout
on: pull_request
jobs:
  bool-job:
    runs-on: ubuntu-latest
    timeout-minutes: true
    steps:
      - run: echo ok
YAML

  cat >"$tmpdir/string.yml" <<'YAML'
name: String Timeout
on: pull_request
jobs:
  str-job:
    runs-on: ubuntu-latest
    timeout-minutes: "10"
    steps:
      - run: echo ok
YAML

  run_self_test_suite "$tmpdir"
  AIW_NO_PYYAML=1 run_self_test_suite "$tmpdir"
  echo "check-workflow-timeouts self-test: OK"
}

if [[ "${1:-}" == "--self-test" ]]; then
  self_test
else
  run_check "$@"
fi
