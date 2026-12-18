# Contributing

Thanks for your interest in Carapace. Bug reports, ideas and pull requests are welcome.

## Before you start

- For anything larger than a small fix, open an issue first to agree on the approach.
- Security issues go through [SECURITY.md](SECURITY.md), not public issues.

## Setup

Prerequisites: Rust (rustup installs the version pinned in `rust-toolchain.toml`) and the system libraries listed under "Build from source" in the [README](README.md).

```
cargo run -p carapace-app
```

## Checks

Every pull request must pass the same checks as CI:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

End-to-end tests need Docker; see [e2e/README.md](e2e/README.md).

## Guidelines

- Keep changes small and focused, with tests for what they change.
- `crates/core` has no UI: SSH, SFTP, transfers, keys, secrets, configuration and HTTP, with their tests.
- `crates/app` is the GPUI app. Screens are built from GPUI Kit components; shared pieces live in `crates/app/src/ui/` as `RenderOnce` components that implement `Styled`, so callers can restyle them.
- Every text goes through `t("key", "English")`; the key and its English text live in `crates/app/i18n/en/`, and a test checks they match.
- Security rules are not negotiable: no secret in clear text anywhere (files, logs, errors, messages to the interface), host key verification always on, generated private keys owner-only.
- Code, comments and commit messages are in English. Comments explain why, not what.

## License

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).
