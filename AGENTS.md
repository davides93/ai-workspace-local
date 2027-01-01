# AGENTS.md

Instructions for coding agents and contributors working in **AI Workspace Local** (`ai-workspace-local`).

## Prerequisites

- **Rust 1.85+** (with `rustfmt` and `clippy`)
- **Node 22** (with `npm`)
- **Git**

No Python or root `package.json` is required.

## Pre-commit hooks

Activate the repository's lightweight Git hooks once per clone:

```sh
git config core.hooksPath .githooks
```

`.githooks/pre-commit` uses portable POSIX `sh` and inspects staged files:

- When any `.rs` file is staged: runs `cargo fmt --all -- --check` (configured by `rustfmt.toml`).
- When any file under `apps/ui/` is staged: runs `npm --prefix apps/ui run lint` (Biome, configured by `apps/ui/biome.json`) and `npm --prefix apps/ui run typecheck`.
- When neither Rust nor `apps/ui/` files are staged (for example, documentation-only commits): skips both checks.

Heavier checks (`cargo clippy --all-targets -- -D warnings`, `cargo test`, Playwright E2E, and accessibility suites) are intentionally kept out of `.githooks/pre-commit` and must be run before opening a pull request.

## Local CI commands

Run the commands below to match `.github/workflows/ci.yml` locally before opening or updating a pull request.

### Local CI Checks (CI Scripts)

Self-tests and unit tests (`workflow-pins`, `workflow-lint`, and `ci-scripts` jobs):

```sh
bash scripts/ci/check-workflow-pins.sh --self-test
bash scripts/ci/check-dockerfile-pins.sh --self-test
bash scripts/ci/check-workflow-timeouts.sh --self-test
node --test 'scripts/ci/*.test.mjs'
```

Live guardrail scans against the repository:

```sh
bash scripts/ci/check-workflow-pins.sh
bash scripts/ci/check-dockerfile-pins.sh
bash scripts/ci/check-workflow-timeouts.sh
```

### Workflow and release tool pins (`workflow-pins` job)

```sh
bash scripts/ci/check-workflow-pins.sh
bash scripts/ci/check-dockerfile-pins.sh
bash scripts/ci/check-release-tool-pins.sh --self-test
bash scripts/ci/check-release-tool-pins.sh
```

### Workflows and shell scripts (`workflow-pins` and `workflow-lint` jobs)

```sh
bash scripts/ci/check-workflow-pins.sh
bash scripts/ci/check-dockerfile-pins.sh
bash scripts/ci/check-workflow-timeouts.sh
actionlint
git ls-files -z '*.sh' | xargs -0 shellcheck
```

When `shellcheck` is installed on `PATH`, `actionlint` automatically lints inline `run:` blocks in `.github/workflows/*.yml` as well. The CI helper scripts also support `--self-test` (for example `bash scripts/ci/select-targets.sh --self-test`).

### Rust (`core` job)

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo test -p aiw-agent -p aiw-engine -p aiw-server --bench shellparse --bench hot_paths --bench server
```

#### Workspace Notes

- `apps/desktop/src-tauri` is intentionally excluded from `default-members` in `Cargo.toml` so default `cargo` commands work on headless Linux runners without WebKitGTK. Avoid `--workspace` when checking or testing the default Rust crates on headless machines.
- Formatting rules live in `rustfmt.toml` (`max_width = 140`, `use_small_heuristics = "Max"`).
- Do not add `#[allow(...)]` attributes or disable Clippy rules to silence warnings; fix the underlying code instead.
- On Linux, shell sandbox tests require `bubblewrap`.

### Container and real-keychain tests (`core-windows`, `macos-tests`, and `keychain` jobs)

Platform container tests (run on Windows via `core-windows` and on macOS via `macos-tests`):

```sh
cargo test -p aiw-hw containers
cargo test -p aiw-engine agent_computer
```

Real OS keychain tests (`#[ignore]`; run on macOS via `macos-tests` and on Windows/Linux via `keychain`):

```sh
cargo test -p aiw-engine --lib vault::tests::real_keychain -- --ignored --nocapture --test-threads=1
```

### Browser tools (`browser-tools` job)

Requires Chrome or Chromium installed on `PATH` (or configured via `AIW_CHROME=/path/to/chrome`). On Linux, tests run headless automatically when `DISPLAY` and `WAYLAND_DISPLAY` are unset:

```sh
cargo test -p aiw-tools browser -- --ignored --test-threads=1
```

### UI (`ui` job — in `apps/ui`, or via `npm --prefix apps/ui ...`)

```sh
npm --prefix apps/ui ci
npm --prefix apps/ui run lint
npm --prefix apps/ui run typecheck
npm --prefix apps/ui test
npm --prefix apps/ui run build
npm --prefix apps/ui run build:mockup
npm --prefix apps/ui run check:bundle
npm --prefix apps/ui run test:smoke
```

Local Biome autofix helpers:

```sh
npm --prefix apps/ui run format      # biome format --write .
npm --prefix apps/ui run check:fix   # biome check --write .
```

### UI E2E and accessibility (`ui-e2e` and `ui-a11y-wcag22` jobs)

Requires `npm --prefix apps/ui run build:mockup` and a Chromium binary (`npx playwright install --with-deps chromium` or `AIW_CHROMIUM=/path/to/chromium`):

```sh
npm --prefix apps/ui run test:e2e
npm --prefix apps/ui run test:a11y
npm --prefix apps/ui run test:a11y:wcag22
```

### AG-UI client integration (`agui-client` job)

```sh
cargo build -p aiw-cli
npm --prefix tests/agui-client ci && npm --prefix tests/agui-client test
npm --prefix tests/agui-copilotkit ci && npm --prefix tests/agui-copilotkit test
```

### Tauri desktop shell (`desktop-linux` job)

Requires a built `apps/ui` bundle and WebKitGTK system libraries on Linux (`libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libxdo-dev`):

```sh
npm ci --prefix apps/ui && npm run build --prefix apps/ui
cargo clippy -p aiw-desktop -p tauri-plugin-aiw-native --all-targets -- -D warnings
cargo build -p aiw-desktop -p tauri-plugin-aiw-native
cargo test -p tauri-plugin-aiw-native
```

### Tauri desktop shell — Mac App Store (`.github/workflows/macos-mas-check.yml`)

Requires macOS (Xcode command line tools / `xcrun swiftc`) and a built `apps/ui` bundle. Compiles `Browser.swift` and `Folders.swift`, lints `mas`-gated Rust code, and runs `tauri-plugin-aiw-native` tests with both macOS sandbox features enabled:

```sh
npm ci --prefix apps/ui && npm run build --prefix apps/ui
cargo clippy -p aiw-desktop -p tauri-plugin-aiw-native --features aiw-desktop/mas --all-targets -- -D warnings
cargo test -p tauri-plugin-aiw-native --features macos-browser,macos-folders
```

### Dependency audits (`.github/workflows/audit.yml`)

Triggered on pull requests and pushes to `main` when lockfiles (`Cargo.lock`, `Cargo.toml`, `deny.toml`, `apps/ui/package-lock.json`, `apps/desktop/package-lock.json`, `tests/agui-client/package-lock.json`, `tests/agui-copilotkit/package-lock.json`) change:

```sh
cargo audit
cargo deny check advisories bans licenses sources
npm --prefix apps/ui audit --omit=dev --audit-level=high
npm --prefix apps/desktop audit --audit-level=high
node scripts/ci/audit-agui.mjs tests/agui-client
node scripts/ci/audit-agui.mjs tests/agui-copilotkit
```

## Repository conventions

- **Code comments**: English.
- **User-visible UI strings**: Italian **and** English in `apps/ui/src/shared/i18n/` (avoid hardcoded UI copy).
- **Formatting**: `rustfmt.toml` (`max_width = 140`, `use_small_heuristics = "Max"`) for Rust; `apps/ui/biome.json` (2-space indent, double quotes, semicolons) for `apps/ui`.
- **Honesty**: Keep `docs/STATUS.md` accurate ("written" is not "tested") and update `CHANGELOG.md` ("Non rilasciato") for user-visible changes.
- See `CONTRIBUTING.md` for full contribution, commit, changelog, and testing guidelines.
