#!/usr/bin/env bash
# Verifies release tool pinning and supply-chain integrity:
#   1. scripts/ci/release-tools.json declares all required tools with exact versions,
#      immutable HTTPS URLs (no floating /latest/ or win.rustup.rs), and 64-char
#      lowercase SHA-256 digests for binaries.
#   2. scripts/ci/requirements-windows-arm64.txt pins cmake and ninja with exact `==`
#      versions and 64-char lowercase `--hash=sha256:` digests.
#   3. scripts/ci/fetch-verified-binary.ps1 enforces `Get-FileHash` SHA-256 verification.
#   4. `.github/workflows/*.{yml,yaml}` and `scripts/ci/*.ps1` do not execute unpinned
#      `cargo install`, unpinned `pip install`, floating LunarG/rustup URLs, direct
#      unverified `.exe` downloads, or references to unknown manifest tools.
#
# Usage:
#   scripts/ci/check-release-tool-pins.sh               # scans current repository (or ROOT_DIR)
#   scripts/ci/check-release-tool-pins.sh --self-test   # runs built-in pass/fail self-tests
set -euo pipefail

run_check() {
  python3 - <<'PY'
import glob
import json
import os
import re
import sys

ROOT = os.environ.get("ROOT_DIR", ".")

MANIFEST_REL = os.path.join("scripts", "ci", "release-tools.json")
REQUIREMENTS_REL = os.path.join("scripts", "ci", "requirements-windows-arm64.txt")
HELPER_REL = os.path.join("scripts", "ci", "fetch-verified-binary.ps1")

REQUIRED_TOOLS = {
    "artifact-signing-cli": "cargo-crate",
    "vulkan-sdk-windows": "binary",
    "rustup-init-windows-arm64": "binary",
    "llvm-windows-arm64": "binary",
}
REQUIRED_PIP_PACKAGES = ("cmake", "ninja")

SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
VERSION_RE = re.compile(r"^\d+\.\d+\.\d+(?:[.-][0-9A-Za-z.]+)?$")
PIP_PIN_RE = re.compile(r"^([A-Za-z0-9_.-]+)==([0-9A-Za-z._+-]+)(.*)$")
PIP_HASH_RE = re.compile(r"^--hash=sha256:([0-9a-f]{64})$")
FETCH_TOOL_REF_RE = re.compile(
    r"(?:fetch-verified-binary\.ps1|\$fetchScript)[^\r\n]*-Tool\s+['\"]?([A-Za-z0-9._-]+)['\"]?"
)
FLOATING_URL_PATTERNS = (
    ("vulkan.lunarg.com/sdk/latest", "floating LunarG latest version endpoint"),
    ("sdk.lunarg.com/sdk/download/latest", "floating LunarG latest download endpoint"),
    ("win.rustup.rs", "floating rustup redirect URL"),
)


def validate_manifest(root: str, errors: list[str]) -> dict:
    manifest_path = os.path.join(root, MANIFEST_REL)
    if not os.path.isfile(manifest_path):
        errors.append(f"{MANIFEST_REL}: manifest file not found")
        return {}

    try:
        with open(manifest_path, "r", encoding="utf-8") as fh:
            data = json.load(fh)
    except Exception as exc:
        errors.append(f"{MANIFEST_REL}: invalid JSON: {exc}")
        return {}

    if not isinstance(data, dict):
        errors.append(f"{MANIFEST_REL}: root must be a JSON object")
        return {}

    if data.get("schema_version") != 1:
        errors.append(f"{MANIFEST_REL}: schema_version must be 1")

    tools = data.get("tools")
    if not isinstance(tools, dict):
        errors.append(f"{MANIFEST_REL}: 'tools' must be a JSON object")
        return {}

    for req_name, req_kind in REQUIRED_TOOLS.items():
        if req_name not in tools:
            errors.append(f"{MANIFEST_REL}: missing required tool '{req_name}'")
        elif isinstance(tools[req_name], dict) and tools[req_name].get("kind") != req_kind:
            errors.append(
                f"{MANIFEST_REL}: tool '{req_name}' must have kind '{req_kind}', got {tools[req_name].get('kind')!r}"
            )

    for name, entry in tools.items():
        if not isinstance(entry, dict):
            errors.append(f"{MANIFEST_REL}: tool '{name}' must be an object")
            continue

        kind = entry.get("kind")
        version = entry.get("version")
        if not isinstance(version, str) or not VERSION_RE.match(version):
            errors.append(f"{MANIFEST_REL}: tool '{name}' has invalid version {version!r}")

        if kind == "cargo-crate":
            crate = entry.get("crate")
            if not isinstance(crate, str) or not crate.strip():
                errors.append(f"{MANIFEST_REL}: tool '{name}' must specify non-empty 'crate'")
        elif kind == "binary":
            url = entry.get("url")
            sha256 = entry.get("sha256")
            if not isinstance(url, str) or not url.startswith("https://"):
                errors.append(f"{MANIFEST_REL}: tool '{name}' url must start with https:// (got {url!r})")
            else:
                lower_url = url.lower()
                if "/latest/" in lower_url or "win.rustup.rs" in lower_url:
                    errors.append(f"{MANIFEST_REL}: tool '{name}' url must be immutable, not floating ({url!r})")
                if isinstance(version, str) and version and version not in url:
                    errors.append(f"{MANIFEST_REL}: tool '{name}' url must contain pinned version {version!r} ({url!r})")
            if not isinstance(sha256, str) or not SHA256_RE.match(sha256):
                errors.append(
                    f"{MANIFEST_REL}: tool '{name}' sha256 must be a 64-char lowercase hex digest (got {sha256!r})"
                )
        else:
            errors.append(f"{MANIFEST_REL}: tool '{name}' has unsupported kind {kind!r}")

    return tools


def validate_requirements(root: str, errors: list[str]) -> int:
    req_path = os.path.join(root, REQUIREMENTS_REL)
    if not os.path.isfile(req_path):
        errors.append(f"{REQUIREMENTS_REL}: pip requirements lockfile not found")
        return 0

    logical_lines: list[tuple[int, str]] = []
    buf = ""
    start_lineno = None
    with open(req_path, "r", encoding="utf-8") as fh:
        for lineno, raw in enumerate(fh, 1):
            line = raw.rstrip("\r\n")
            stripped = line.strip()
            if not buf and (not stripped or stripped.startswith("#")):
                continue
            if start_lineno is None:
                start_lineno = lineno
            if line.rstrip().endswith("\\"):
                buf = (buf + " " + line.rstrip()[:-1].strip()).strip()
                continue
            full = (buf + " " + stripped).strip() if buf else stripped
            logical_lines.append((start_lineno, full))
            buf = ""
            start_lineno = None
    if buf and start_lineno is not None:
        logical_lines.append((start_lineno, buf))

    seen_pkgs: set[str] = set()
    for lineno, entry in logical_lines:
        m = PIP_PIN_RE.match(entry)
        if not m:
            errors.append(f"{REQUIREMENTS_REL}:{lineno}: requirement must pin exact version with '==': {entry!r}")
            continue
        pkg = m.group(1).lower()
        rest = m.group(3).strip()
        seen_pkgs.add(pkg)
        tokens = rest.split()
        hashes = [t for t in tokens if t.startswith("--hash=")]
        if not hashes:
            errors.append(f"{REQUIREMENTS_REL}:{lineno}: package '{pkg}' is missing --hash=sha256:<64-hex>")
            continue
        for tok in tokens:
            if not PIP_HASH_RE.match(tok):
                errors.append(
                    f"{REQUIREMENTS_REL}:{lineno}: invalid hash token {tok!r} for package '{pkg}' "
                    f"(expected --hash=sha256:<64-lowercase-hex>)"
                )

    for req_pkg in REQUIRED_PIP_PACKAGES:
        if req_pkg not in seen_pkgs:
            errors.append(f"{REQUIREMENTS_REL}: missing required pinned package '{req_pkg}'")

    return len(seen_pkgs)


def validate_helper(root: str, errors: list[str]) -> None:
    helper_path = os.path.join(root, HELPER_REL)
    if not os.path.isfile(helper_path):
        errors.append(f"{HELPER_REL}: shared PowerShell download helper not found")
        return
    with open(helper_path, "r", encoding="utf-8") as fh:
        content = fh.read()
    if "Get-FileHash" not in content or "-Algorithm SHA256" not in content:
        errors.append(f"{HELPER_REL}: helper must verify downloads using Get-FileHash -Algorithm SHA256")


def scan_files(root: str, tools: dict, errors: list[str]) -> int:
    wf_dir = os.path.join(root, ".github", "workflows")
    ps_dir = os.path.join(root, "scripts", "ci")
    candidates = sorted(
        glob.glob(os.path.join(wf_dir, "*.yml"))
        + glob.glob(os.path.join(wf_dir, "*.yaml"))
        + glob.glob(os.path.join(ps_dir, "*.ps1"))
    )

    helper_norm = os.path.normpath(os.path.join(root, HELPER_REL))

    for path in candidates:
        rel = os.path.relpath(path, root)
        is_helper = os.path.normpath(path) == helper_norm

        with open(path, "r", encoding="utf-8") as fh:
            for lineno, raw in enumerate(fh, 1):
                line = raw.rstrip("\r\n")
                stripped = line.strip()
                if not stripped or stripped.startswith("#"):
                    continue

                for needle, desc in FLOATING_URL_PATTERNS:
                    if needle in line:
                        errors.append(f"{rel}:{lineno}: disallowed {desc} ({needle})")

                if re.search(r"\bcargo\s+install\b", line):
                    if "--version" not in line or "--locked" not in line:
                        errors.append(
                            f"{rel}:{lineno}: `cargo install` must specify both `--version` and `--locked`"
                        )

                if re.search(r"\bpip\s+install\b", line):
                    if "--require-hashes" not in line:
                        errors.append(
                            f"{rel}:{lineno}: `pip install` must specify `--require-hashes`"
                        )

                if not is_helper:
                    if re.search(r"\b(curl\.exe|Invoke-WebRequest)\b", line) and ".exe" in line.lower():
                        errors.append(
                            f"{rel}:{lineno}: direct `.exe` download outside {HELPER_REL} is disallowed"
                        )

                for m in FETCH_TOOL_REF_RE.finditer(line):
                    ref_tool = m.group(1)
                    if ref_tool not in tools:
                        errors.append(
                            f"{rel}:{lineno}: references unknown tool '{ref_tool}' not in {MANIFEST_REL}"
                        )
                    elif isinstance(tools[ref_tool], dict) and tools[ref_tool].get("kind") != "binary":
                        errors.append(
                            f"{rel}:{lineno}: references non-binary tool '{ref_tool}' via fetch-verified-binary.ps1"
                        )

    return len(candidates)


def main() -> int:
    errors: list[str] = []
    tools = validate_manifest(ROOT, errors)
    pip_count = validate_requirements(ROOT, errors)
    validate_helper(ROOT, errors)
    scanned_count = scan_files(ROOT, tools, errors)

    if errors:
        print("Error: release tool pin check failed:", file=sys.stderr)
        for err in errors:
            print(f"  {err}", file=sys.stderr)
        return 1

    print(
        f"OK: {len(tools)} release tool(s) in {MANIFEST_REL}, {pip_count} hash-pinned pip package(s) "
        f"in {REQUIREMENTS_REL}, and {scanned_count} workflow/script file(s) verified."
    )
    return 0


sys.exit(main())
PY
}

write_valid_fixture() {
  local dir="$1"
  mkdir -p "$dir/.github/workflows" "$dir/scripts/ci"

  cat >"$dir/scripts/ci/release-tools.json" <<'JSON'
{
  "schema_version": 1,
  "tools": {
    "artifact-signing-cli": {
      "kind": "cargo-crate",
      "crate": "artifact-signing-cli",
      "version": "0.12.0"
    },
    "vulkan-sdk-windows": {
      "kind": "binary",
      "version": "1.4.370.0",
      "url": "https://sdk.lunarg.com/sdk/download/1.4.370.0/windows/vulkan_sdk.exe",
      "sha256": "05b984f7279c82b5e4cee9db326ade1f759230fa07a37f5f1f486f158f3a4102"
    },
    "rustup-init-windows-arm64": {
      "kind": "binary",
      "version": "1.29.4",
      "url": "https://static.rust-lang.org/rustup/archive/1.29.4/aarch64-pc-windows-msvc/rustup-init.exe",
      "sha256": "0d1c9c7694cc96d5d578fbc014b0dad3ee9672759a8647e2db36198ba9fa8297"
    },
    "llvm-windows-arm64": {
      "kind": "binary",
      "version": "19.1.7",
      "url": "https://github.com/llvm/llvm-project/releases/download/llvmorg-19.1.7/LLVM-19.1.7-woa64.exe",
      "sha256": "08d871c9a20caf0987ede1a4e44d489e28854c9f2fff3da98b486891f4856e05"
    }
  }
}
JSON

  cat >"$dir/scripts/ci/requirements-windows-arm64.txt" <<'TXT'
cmake==4.5.1 \
    --hash=sha256:55ab6f654bf2c1f2606ff63c4d8bb2a9dfd1e8a02e584beef3dfb5378b5e1d48
ninja==1.13.2 \
    --hash=sha256:1db9852e528efa7702f5123969f86678663e46d57ff28ab13f5fd84d64a85fb1
TXT

  cat >"$dir/scripts/ci/fetch-verified-binary.ps1" <<'PS1'
$actualSha = (Get-FileHash -LiteralPath $Destination -Algorithm SHA256).Hash.ToLowerInvariant()
PS1

  cat >"$dir/scripts/ci/setup-windows-arm64.ps1" <<'PS1'
$fetchScript = Join-Path $PSScriptRoot 'fetch-verified-binary.ps1'
& $fetchScript -Tool 'rustup-init-windows-arm64' -Destination $exe
& $fetchScript -Tool 'llvm-windows-arm64' -Destination $installer
& python -m pip install --user --require-hashes -r scripts/ci/requirements-windows-arm64.txt
PS1

  cat >"$dir/.github/workflows/release.yml" <<'YAML'
name: Release
on: workflow_dispatch
jobs:
  build:
    runs-on: windows-latest
    steps:
      - run: |
          cargo install artifact-signing-cli --version $cliVersion --locked
          ./scripts/ci/fetch-verified-binary.ps1 -Tool 'vulkan-sdk-windows' -Destination $installer
YAML
}

self_test() {
  _SELF_TEST_TMPDIR="$(mktemp -d)"
  trap 'rm -rf -- "${_SELF_TEST_TMPDIR:-}"' EXIT
  local tmpdir="$_SELF_TEST_TMPDIR"

  assert_pass() {
    local desc="$1"
    local dir="$2"
    if ! ROOT_DIR="$dir" run_check >/dev/null 2>&1; then
      echo "FAIL ($desc): expected pass, got failure" >&2
      ROOT_DIR="$dir" run_check >&2 || true
      exit 1
    fi
  }

  assert_fail() {
    local desc="$1"
    local dir="$2"
    if ROOT_DIR="$dir" run_check >/dev/null 2>&1; then
      echo "FAIL ($desc): expected failure, got pass" >&2
      exit 1
    fi
  }

  # 1. Valid fixture passes
  local good="$tmpdir/good"
  write_valid_fixture "$good"
  assert_pass "valid fixture" "$good"

  # 2. Uppercase SHA-256 in manifest fails
  local bad_upper="$tmpdir/bad_upper"
  write_valid_fixture "$bad_upper"
  sed -i 's/05b984f7279c82b5e4cee9db326ade1f759230fa07a37f5f1f486f158f3a4102/05B984F7279C82B5E4CEE9DB326ADE1F759230FA07A37F5F1F486F158F3A4102/' "$bad_upper/scripts/ci/release-tools.json"
  assert_fail "uppercase sha256" "$bad_upper"

  # 3. Short SHA-256 in manifest fails
  local bad_short="$tmpdir/bad_short"
  write_valid_fixture "$bad_short"
  sed -i 's/05b984f7279c82b5e4cee9db326ade1f759230fa07a37f5f1f486f158f3a4102/05b984f7279c/' "$bad_short/scripts/ci/release-tools.json"
  assert_fail "short sha256" "$bad_short"

  # 4. Floating URL in manifest fails
  local bad_float_manifest="$tmpdir/bad_float_manifest"
  write_valid_fixture "$bad_float_manifest"
  sed -i 's|https://sdk.lunarg.com/sdk/download/1.4.370.0/windows/vulkan_sdk.exe|https://sdk.lunarg.com/sdk/download/latest/windows/vulkan-sdk.exe|' "$bad_float_manifest/scripts/ci/release-tools.json"
  assert_fail "floating url in manifest" "$bad_float_manifest"

  # 5. Unpinned cargo install in workflow fails
  local bad_cargo="$tmpdir/bad_cargo"
  write_valid_fixture "$bad_cargo"
  # shellcheck disable=SC2016 # $cliVersion is literal text in the workflow
  sed -i 's/cargo install artifact-signing-cli --version \$cliVersion --locked/cargo install artifact-signing-cli --locked/' "$bad_cargo/.github/workflows/release.yml"
  assert_fail "unpinned cargo install" "$bad_cargo"

  # 6. Unpinned pip install in setup script fails
  local bad_pip="$tmpdir/bad_pip"
  write_valid_fixture "$bad_pip"
  sed -i 's/--require-hashes -r scripts\/ci\/requirements-windows-arm64.txt/cmake ninja/' "$bad_pip/scripts/ci/setup-windows-arm64.ps1"
  assert_fail "unpinned pip install" "$bad_pip"

  # 7. Floating LunarG latest URL in workflow fails
  local bad_lunarg="$tmpdir/bad_lunarg"
  write_valid_fixture "$bad_lunarg"
  printf '          Invoke-RestMethod -Uri https://vulkan.lunarg.com/sdk/latest/windows.txt\n' >>"$bad_lunarg/.github/workflows/release.yml"
  assert_fail "floating lunarg endpoint in workflow" "$bad_lunarg"

  # 8. Missing hash in requirements lockfile fails
  local bad_req="$tmpdir/bad_req"
  write_valid_fixture "$bad_req"
  printf 'cmake==4.5.1\nninja==1.13.2\n' >"$bad_req/scripts/ci/requirements-windows-arm64.txt"
  assert_fail "missing hash in requirements" "$bad_req"

  # 9. Unknown tool reference fails (workflow and ps1)
  local bad_ref="$tmpdir/bad_ref"
  write_valid_fixture "$bad_ref"
  sed -i 's/vulkan-sdk-windows/unknown-tool/' "$bad_ref/.github/workflows/release.yml"
  assert_fail "unknown tool reference in workflow" "$bad_ref"

  local bad_ref_ps1="$tmpdir/bad_ref_ps1"
  write_valid_fixture "$bad_ref_ps1"
  sed -i 's/llvm-windows-arm64/unknown-arm-tool/' "$bad_ref_ps1/scripts/ci/setup-windows-arm64.ps1"
  assert_fail "unknown tool reference in ps1" "$bad_ref_ps1"

  # 10. Direct unverified .exe download outside helper fails
  local bad_direct="$tmpdir/bad_direct"
  write_valid_fixture "$bad_direct"
  printf '& curl.exe -o foo.exe https://example.com/foo.exe\n' >>"$bad_direct/scripts/ci/setup-windows-arm64.ps1"
  assert_fail "direct exe download outside helper" "$bad_direct"

  echo "check-release-tool-pins self-test: OK"
}

if [[ "${1:-}" == "--self-test" ]]; then
  self_test
else
  run_check
fi
