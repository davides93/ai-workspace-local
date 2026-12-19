# AGENTS.md

Instructions for coding agents working in `ai-workspace-local`.

## Local CI Checks (Rust)

Run the same checks executed by the `core` job in `.github/workflows/ci.yml` from the repository root before opening or updating a pull request:

```bash
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo test -p aiw-agent -p aiw-engine -p aiw-server --bench shellparse --bench hot_paths --bench server
```

### Workspace Notes

- `apps/desktop/src-tauri` is intentionally excluded from `default-members` in `Cargo.toml` so default `cargo` commands work on headless Linux runners without WebKitGTK. Avoid `--workspace` when checking or testing the default Rust crates on headless machines.
- Formatting rules live in `rustfmt.toml` (`max_width = 140`, `use_small_heuristics = "Max"`).
- Do not add `#[allow(...)]` attributes or disable Clippy rules to silence warnings; fix the underlying code instead.
- On Linux, shell sandbox tests require `bubblewrap`.

## Local CI Checks (UI)

When modifying `apps/ui`, run the UI checks from `apps/ui`:

```bash
npm ci
npm run typecheck
npm test
npm run build
npm run build:mockup
npm run check:bundle
npm run test:smoke
npm run test:e2e
npm run test:a11y
```

## Conventions

- Code comments are in English.
- User-visible strings in `apps/ui` must be provided in both Italian and English via `apps/ui/src/shared/i18n/`.
- See `CONTRIBUTING.md` for full contribution, commit, changelog, and testing guidelines.
