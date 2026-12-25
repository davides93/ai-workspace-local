#!/usr/bin/env bash
# Shared release preflight check for release.yml, store.yml, and release-check.yml.
#
# Verifies:
#   1. All five version manifests declare the exact same version string:
#      - Cargo.toml ([workspace.package].version)
#      - apps/desktop/plugins/tauri-plugin-aiw-native/Cargo.toml ([package].version)
#      - apps/desktop/src-tauri/tauri.conf.json (.version)
#      - apps/desktop/package.json (.version)
#      - apps/ui/package.json (.version)
#   2. Store build numbers in apps/desktop/src-tauri/tauri.conf.json are valid and match:
#      - bundle.android.versionCode (positive integer, rejecting booleans)
#      - bundle.macOS.bundleVersion (positive integer string without leading zeros/whitespace)
#      - bundle.iOS.bundleVersion (positive integer string without leading zeros/whitespace)
#   3. When RELEASE_TAG is non-empty, it starts with `v` and matches `v<version>`.
#   4. When RELEASE_TAG is non-empty and CHECK_RELEASE_NOTES is enabled (default: true),
#      docs/release-notes/<RELEASE_TAG>.md exists and is not empty.
#   5. When GITHUB_OUTPUT is set, appends `full=<version>` and `short=<version without -suffix>`.
#
# Usage:
#   scripts/ci/check-release-preflight.sh                  # manifest parity check (dry-run / PR)
#   RELEASE_TAG=v0.5.0-beta.16 scripts/ci/check-release-preflight.sh
#   RELEASE_TAG=v0.5.0-beta.16 CHECK_RELEASE_NOTES=false scripts/ci/check-release-preflight.sh
#   scripts/ci/check-release-preflight.sh --self-test      # runs built-in fixture tests
#
# Environment:
#   RELEASE_TAG          Optional release tag (e.g. v0.5.0-beta.16). Empty = dry-run / parity only.
#   CHECK_RELEASE_NOTES  true|1|yes (default) or false|0|no to skip release-notes check.
#   ROOT_DIR             Repository root directory (default: .).
#   GITHUB_OUTPUT        When set, appends `full=...` and `short=...` outputs.
set -euo pipefail

run_preflight() {
  python3 - <<'PY'
import json
import os
import re
import sys
import tomllib

MANIFESTS = [
    ("Cargo.toml", "toml", ("workspace", "package", "version")),
    ("apps/desktop/plugins/tauri-plugin-aiw-native/Cargo.toml", "toml", ("package", "version")),
    ("apps/desktop/src-tauri/tauri.conf.json", "json", ("version",)),
    ("apps/desktop/package.json", "json", ("version",)),
    ("apps/ui/package.json", "json", ("version",)),
]
TAURI_CONF_PATH = "apps/desktop/src-tauri/tauri.conf.json"
STORE_BUILD_FIELDS = [
    (("bundle", "android", "versionCode"), "int"),
    (("bundle", "macOS", "bundleVersion"), "str"),
    (("bundle", "iOS", "bundleVersion"), "str"),
]
POSITIVE_INT_STR_RE = re.compile(r"^[1-9][0-9]*$")


def emit_error(msg: str) -> None:
    print(f"::error::{msg}", file=sys.stderr)


def parse_bool(name: str, raw: str, default: bool) -> bool:
    val = raw.strip().lower()
    if val == "":
        return default
    if val in ("1", "true", "yes"):
        return True
    if val in ("0", "false", "no"):
        return False
    emit_error(f"Invalid boolean value for {name}: {raw!r} (expected true/false or 1/0)")
    sys.exit(1)


def read_manifest_version(root: str, rel_path: str, kind: str, key_path: tuple[str, ...]):
    full_path = os.path.join(root, rel_path)
    if not os.path.isfile(full_path):
        emit_error(f"Missing version manifest: {rel_path}")
        return None
    try:
        if kind == "toml":
            with open(full_path, "rb") as fh:
                data = tomllib.load(fh)
        elif kind == "json":
            with open(full_path, "r", encoding="utf-8") as fh:
                data = json.load(fh)
        else:
            raise ValueError(f"Unsupported manifest kind: {kind}")
    except Exception as exc:
        emit_error(f"Failed to parse {rel_path}: {exc}")
        return None

    cur = data
    for key in key_path:
        if not isinstance(cur, dict) or key not in cur:
            dotted = ".".join(key_path)
            emit_error(f"Missing `{dotted}` in {rel_path}")
            return None
        cur = cur[key]

    if not isinstance(cur, str) or not cur.strip() or cur != cur.strip() or "\n" in cur or "\r" in cur:
        dotted = ".".join(key_path)
        emit_error(f"Invalid `{dotted}` value in {rel_path}: {cur!r}")
        return None

    return cur


def validate_store_build_numbers(root: str):
    full_path = os.path.join(root, TAURI_CONF_PATH)
    if not os.path.isfile(full_path):
        emit_error(f"Missing version manifest: {TAURI_CONF_PATH}")
        return None
    try:
        with open(full_path, "r", encoding="utf-8") as fh:
            data = json.load(fh)
    except Exception as exc:
        emit_error(f"Failed to parse {TAURI_CONF_PATH}: {exc}")
        return None

    errors = 0
    builds: list[tuple[str, str]] = []

    for key_path, expected_type in STORE_BUILD_FIELDS:
        dotted = ".".join(key_path)
        cur = data
        missing = False
        for key in key_path:
            if not isinstance(cur, dict) or key not in cur:
                emit_error(f"Missing `{dotted}` in {TAURI_CONF_PATH}")
                errors += 1
                missing = True
                break
            cur = cur[key]
        if missing:
            continue

        if expected_type == "int":
            if isinstance(cur, bool) or not isinstance(cur, int) or cur <= 0:
                emit_error(
                    f"Invalid `{dotted}` value in {TAURI_CONF_PATH}: {cur!r} (expected a positive integer)"
                )
                errors += 1
                continue
            builds.append((dotted, str(cur)))
        elif expected_type == "str":
            if not isinstance(cur, str) or not POSITIVE_INT_STR_RE.fullmatch(cur):
                emit_error(
                    f"Invalid `{dotted}` value in {TAURI_CONF_PATH}: {cur!r} (expected a positive integer string without leading zeros or whitespace)"
                )
                errors += 1
                continue
            builds.append((dotted, cur))

    if errors > 0:
        return None

    canonical_field, canonical_build = builds[0]
    mismatches = [(field, val) for field, val in builds[1:] if val != canonical_build]
    if mismatches:
        for field, val in mismatches:
            emit_error(
                f"Store build number mismatch in {TAURI_CONF_PATH}: `{field}` is {val!r}, expected {canonical_build!r} (from `{canonical_field}`)"
            )
        return None

    return canonical_build


def main() -> int:
    root = os.environ.get("ROOT_DIR", ".")
    release_tag = os.environ.get("RELEASE_TAG", "")
    check_notes = parse_bool(
        "CHECK_RELEASE_NOTES",
        os.environ.get("CHECK_RELEASE_NOTES", ""),
        default=True,
    )

    errors = 0
    versions: list[tuple[str, str]] = []

    for rel_path, kind, key_path in MANIFESTS:
        ver = read_manifest_version(root, rel_path, kind, key_path)
        if ver is None:
            errors += 1
        else:
            versions.append((rel_path, ver))

    if errors > 0:
        return 1

    canonical_file, canonical_ver = versions[0]
    mismatches = [(path, ver) for path, ver in versions[1:] if ver != canonical_ver]
    if mismatches:
        for path, ver in mismatches:
            emit_error(
                f"Version mismatch in {path}: found {ver!r}, expected {canonical_ver!r} (from {canonical_file})"
            )
        return 1

    unified_version = canonical_ver

    if validate_store_build_numbers(root) is None:
        return 1

    if release_tag != "":
        expected_tag = f"v{unified_version}"
        if not release_tag.startswith("v"):
            emit_error(
                f"Release tag {release_tag!r} must start with 'v' and match manifest version ({expected_tag!r})"
            )
            errors += 1
        elif release_tag != expected_tag:
            emit_error(
                f"Release tag {release_tag!r} does not match manifest version {unified_version!r} (expected {expected_tag!r})"
            )
            errors += 1

        if check_notes:
            if "/" in release_tag or "\\" in release_tag or ".." in release_tag:
                emit_error(f"Release tag {release_tag!r} contains invalid path characters")
                errors += 1
            else:
                notes_rel = os.path.join("docs", "release-notes", f"{release_tag}.md")
                notes_full = os.path.join(root, notes_rel)
                if not os.path.isfile(notes_full):
                    emit_error(f"Missing release notes file: {notes_rel}")
                    errors += 1
                else:
                    try:
                        with open(notes_full, "r", encoding="utf-8") as fh:
                            content = fh.read()
                    except Exception as exc:
                        emit_error(f"Failed to read release notes file {notes_rel}: {exc}")
                        errors += 1
                    else:
                        if not content.strip():
                            emit_error(f"Release notes file is empty: {notes_rel}")
                            errors += 1

    if errors > 0:
        return 1

    short_version = unified_version.split("-", 1)[0]
    github_output = os.environ.get("GITHUB_OUTPUT", "")
    if github_output:
        with open(github_output, "a", encoding="utf-8") as fh:
            fh.write(f"full={unified_version}\n")
            fh.write(f"short={short_version}\n")

    if release_tag:
        notes_status = "notes verified" if check_notes else "notes check skipped"
        print(
            f"Release preflight OK: 5 manifests match {unified_version}, tag {release_tag} verified ({notes_status})."
        )
    else:
        print(
            f"Release preflight OK: 5 manifests match {unified_version} (dry-run / parity check, no tag specified)."
        )
    return 0


sys.exit(main())
PY
}

write_fixture() {
  local dir="$1"
  local v_root="$2"
  local v_plugin="$3"
  local v_tauri="$4"
  local v_desktop="$5"
  local v_ui="$6"
  local b_android="${7:-5019}"
  local b_macos=${8:-'"5019"'}
  local b_ios=${9:-'"5019"'}

  mkdir -p \
    "$dir/apps/desktop/plugins/tauri-plugin-aiw-native" \
    "$dir/apps/desktop/src-tauri" \
    "$dir/apps/ui" \
    "$dir/docs/release-notes"

  cat >"$dir/Cargo.toml" <<EOF
[workspace]
members = ["crates/aiw-core"]

[workspace.package]
version = "$v_root"
edition = "2021"
EOF

  cat >"$dir/apps/desktop/plugins/tauri-plugin-aiw-native/Cargo.toml" <<EOF
[package]
name = "tauri-plugin-aiw-native"
version = "$v_plugin"
edition = "2021"
EOF

  local android_json="{}"
  if [[ "$b_android" != "OMIT" ]]; then
    android_json="{ \"versionCode\": $b_android }"
  fi
  local macos_json="{}"
  if [[ "$b_macos" != "OMIT" ]]; then
    macos_json="{ \"bundleVersion\": $b_macos }"
  fi
  local ios_json="{}"
  if [[ "$b_ios" != "OMIT" ]]; then
    ios_json="{ \"bundleVersion\": $b_ios }"
  fi

  cat >"$dir/apps/desktop/src-tauri/tauri.conf.json" <<EOF
{
  "productName": "AI Workspace Local",
  "version": "$v_tauri",
  "bundle": {
    "android": $android_json,
    "macOS": $macos_json,
    "iOS": $ios_json
  }
}
EOF

  cat >"$dir/apps/desktop/package.json" <<EOF
{
  "name": "@aiw/desktop",
  "version": "$v_desktop"
}
EOF

  cat >"$dir/apps/ui/package.json" <<EOF
{
  "name": "@aiw/ui",
  "version": "$v_ui"
}
EOF
}

self_test() {
  _SELF_TEST_TMPDIR="$(mktemp -d)"
  trap 'rm -rf -- "${_SELF_TEST_TMPDIR:-}"' EXIT
  local tmpdir="$_SELF_TEST_TMPDIR"

  local err_file="$tmpdir/stderr.log"
  local out_file="$tmpdir/github_output.txt"

  assert_pass() {
    local desc="$1"
    shift
    : >"$err_file"
    if ! "$@" >/dev/null 2>"$err_file"; then
      echo "FAIL ($desc): expected success, got failure:" >&2
      cat "$err_file" >&2
      exit 1
    fi
  }

  assert_fail() {
    local desc="$1"
    local expected_substr="$2"
    shift 2
    : >"$err_file"
    if "$@" >/dev/null 2>"$err_file"; then
      echo "FAIL ($desc): expected failure, got success" >&2
      exit 1
    fi
    if ! grep -Fq -- "::error::" "$err_file"; then
      echo "FAIL ($desc): missing ::error:: annotation in stderr:" >&2
      cat "$err_file" >&2
      exit 1
    fi
    if ! grep -Fq -- "$expected_substr" "$err_file"; then
      echo "FAIL ($desc): expected '$expected_substr' in stderr:" >&2
      cat "$err_file" >&2
      exit 1
    fi
  }

  # 1. Passing case: matching manifests + matching prerelease tag + non-empty release notes + GITHUB_OUTPUT
  local case_pass="$tmpdir/pass"
  write_fixture "$case_pass" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16"
  printf '# Release v0.5.0-beta.16\n\nChanges.\n' >"$case_pass/docs/release-notes/v0.5.0-beta.16.md"
  : >"$out_file"
  assert_pass "valid prerelease tag + notes" \
    env ROOT_DIR="$case_pass" RELEASE_TAG="v0.5.0-beta.16" CHECK_RELEASE_NOTES="true" GITHUB_OUTPUT="$out_file" "$0"
  if ! grep -qxF "full=0.5.0-beta.16" "$out_file" || ! grep -qxF "short=0.5.0" "$out_file"; then
    echo "FAIL (GITHUB_OUTPUT prerelease): unexpected outputs:" >&2
    cat "$out_file" >&2
    exit 1
  fi

  # 2. Passing case: stable version + store mode (CHECK_RELEASE_NOTES=false, no notes file)
  local case_store="$tmpdir/store"
  write_fixture "$case_store" "1.2.3" "1.2.3" "1.2.3" "1.2.3" "1.2.3"
  : >"$out_file"
  assert_pass "store mode without release notes" \
    env ROOT_DIR="$case_store" RELEASE_TAG="v1.2.3" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="$out_file" "$0"
  if ! grep -qxF "full=1.2.3" "$out_file" || ! grep -qxF "short=1.2.3" "$out_file"; then
    echo "FAIL (GITHUB_OUTPUT stable): unexpected outputs:" >&2
    cat "$out_file" >&2
    exit 1
  fi

  # 3. Dry-run mode: empty RELEASE_TAG, matching manifests, no release notes file
  local case_dry="$tmpdir/dry_run"
  write_fixture "$case_dry" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16"
  assert_pass "dry-run with matching manifests and no notes" \
    env ROOT_DIR="$case_dry" RELEASE_TAG="" CHECK_RELEASE_NOTES="true" GITHUB_OUTPUT="" "$0"

  # 4. Dry-run mode with mismatched manifest -> must fail
  local case_dry_bad="$tmpdir/dry_run_bad"
  write_fixture "$case_dry_bad" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.15"
  assert_fail "dry-run with manifest mismatch" "apps/ui/package.json" \
    env ROOT_DIR="$case_dry_bad" RELEASE_TAG="" CHECK_RELEASE_NOTES="true" GITHUB_OUTPUT="" "$0"

  # 5. Manifest mismatch with tag -> must fail naming mismatched files
  local case_mismatch="$tmpdir/manifest_mismatch"
  write_fixture "$case_mismatch" "0.5.0-beta.16" "0.5.0-beta.15" "0.5.0-beta.16" "0.5.0-beta.14" "0.5.0-beta.16"
  printf 'Notes\n' >"$case_mismatch/docs/release-notes/v0.5.0-beta.16.md"
  assert_fail "manifest mismatch (plugin)" "apps/desktop/plugins/tauri-plugin-aiw-native/Cargo.toml" \
    env ROOT_DIR="$case_mismatch" RELEASE_TAG="v0.5.0-beta.16" CHECK_RELEASE_NOTES="true" GITHUB_OUTPUT="" "$0"
  if ! grep -Fq -- "apps/desktop/package.json" "$err_file"; then
    echo "FAIL (manifest mismatch): expected apps/desktop/package.json in stderr:" >&2
    cat "$err_file" >&2
    exit 1
  fi

  # 6. Tag mismatch: wrong version
  assert_fail "tag mismatch (wrong version)" "does not match manifest version" \
    env ROOT_DIR="$case_pass" RELEASE_TAG="v0.5.0-beta.99" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  # 7. Tag mismatch: missing leading v
  assert_fail "tag mismatch (missing v prefix)" "must start with 'v'" \
    env ROOT_DIR="$case_pass" RELEASE_TAG="0.5.0-beta.16" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  # 8. Missing release notes
  local case_missing_notes="$tmpdir/missing_notes"
  write_fixture "$case_missing_notes" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16"
  assert_fail "missing release notes" "docs/release-notes/v0.5.0-beta.16.md" \
    env ROOT_DIR="$case_missing_notes" RELEASE_TAG="v0.5.0-beta.16" CHECK_RELEASE_NOTES="true" GITHUB_OUTPUT="" "$0"

  # 9. Empty release notes (0 bytes)
  local case_empty_notes="$tmpdir/empty_notes"
  write_fixture "$case_empty_notes" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16"
  : >"$case_empty_notes/docs/release-notes/v0.5.0-beta.16.md"
  assert_fail "empty release notes (0 bytes)" "docs/release-notes/v0.5.0-beta.16.md" \
    env ROOT_DIR="$case_empty_notes" RELEASE_TAG="v0.5.0-beta.16" CHECK_RELEASE_NOTES="true" GITHUB_OUTPUT="" "$0"

  # 10. Empty release notes (whitespace only)
  printf '   \n\t\n' >"$case_empty_notes/docs/release-notes/v0.5.0-beta.16.md"
  assert_fail "empty release notes (whitespace)" "docs/release-notes/v0.5.0-beta.16.md" \
    env ROOT_DIR="$case_empty_notes" RELEASE_TAG="v0.5.0-beta.16" CHECK_RELEASE_NOTES="true" GITHUB_OUTPUT="" "$0"

  # 11. Mismatched store build numbers (macOS and iOS diverge from Android)
  local case_build_mismatch="$tmpdir/build_mismatch"
  write_fixture "$case_build_mismatch" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" \
    5019 '"5018"' '"5017"'
  assert_fail "store build number mismatch (macOS)" "bundle.macOS.bundleVersion" \
    env ROOT_DIR="$case_build_mismatch" RELEASE_TAG="" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"
  if ! grep -Fq -- "bundle.iOS.bundleVersion" "$err_file"; then
    echo "FAIL (store build number mismatch): expected bundle.iOS.bundleVersion in stderr:" >&2
    cat "$err_file" >&2
    exit 1
  fi

  # 12. Missing store build number fields
  local case_missing_android="$tmpdir/missing_android_build"
  write_fixture "$case_missing_android" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" \
    OMIT '"5019"' '"5019"'
  assert_fail "missing bundle.android.versionCode" "Missing \`bundle.android.versionCode\`" \
    env ROOT_DIR="$case_missing_android" RELEASE_TAG="" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  local case_missing_macos="$tmpdir/missing_macos_build"
  write_fixture "$case_missing_macos" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" \
    5019 OMIT '"5019"'
  assert_fail "missing bundle.macOS.bundleVersion" "Missing \`bundle.macOS.bundleVersion\`" \
    env ROOT_DIR="$case_missing_macos" RELEASE_TAG="" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  local case_missing_ios="$tmpdir/missing_ios_build"
  write_fixture "$case_missing_ios" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" \
    5019 '"5019"' OMIT
  assert_fail "missing bundle.iOS.bundleVersion" "Missing \`bundle.iOS.bundleVersion\`" \
    env ROOT_DIR="$case_missing_ios" RELEASE_TAG="" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  # 13. Boolean android versionCode (Python bool is a subclass of int)
  local case_bool_android="$tmpdir/bool_android_build"
  write_fixture "$case_bool_android" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" \
    true '"1"' '"1"'
  assert_fail "boolean bundle.android.versionCode" "Invalid \`bundle.android.versionCode\`" \
    env ROOT_DIR="$case_bool_android" RELEASE_TAG="" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  # 14. Non-positive and string android versionCode
  local case_zero_android="$tmpdir/zero_android_build"
  write_fixture "$case_zero_android" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" \
    0 '"0"' '"0"'
  assert_fail "zero bundle.android.versionCode" "Invalid \`bundle.android.versionCode\`" \
    env ROOT_DIR="$case_zero_android" RELEASE_TAG="" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  local case_str_android="$tmpdir/str_android_build"
  write_fixture "$case_str_android" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" \
    '"5019"' '"5019"' '"5019"'
  assert_fail "string bundle.android.versionCode" "Invalid \`bundle.android.versionCode\`" \
    env ROOT_DIR="$case_str_android" RELEASE_TAG="" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  # 15. Non-numeric, leading-zero, and whitespace Apple bundleVersion values
  local case_alpha_macos="$tmpdir/alpha_macos_build"
  write_fixture "$case_alpha_macos" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" \
    5019 '"abc"' '"5019"'
  assert_fail "non-numeric bundle.macOS.bundleVersion" "Invalid \`bundle.macOS.bundleVersion\`" \
    env ROOT_DIR="$case_alpha_macos" RELEASE_TAG="" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  local case_leading_zero="$tmpdir/leading_zero_ios_build"
  write_fixture "$case_leading_zero" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" \
    5019 '"5019"' '"05019"'
  assert_fail "leading zero in bundle.iOS.bundleVersion" "Invalid \`bundle.iOS.bundleVersion\`" \
    env ROOT_DIR="$case_leading_zero" RELEASE_TAG="" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  local case_ws_macos="$tmpdir/ws_macos_build"
  write_fixture "$case_ws_macos" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" "0.5.0-beta.16" \
    5019 '" 5019"' '"5019"'
  assert_fail "whitespace in bundle.macOS.bundleVersion" "Invalid \`bundle.macOS.bundleVersion\`" \
    env ROOT_DIR="$case_ws_macos" RELEASE_TAG="" CHECK_RELEASE_NOTES="false" GITHUB_OUTPUT="" "$0"

  echo "check-release-preflight: self-test ok"
}

if [[ "${1:-}" == "--self-test" ]]; then
  self_test
else
  run_preflight
fi
