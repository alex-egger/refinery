# Development and the verification gate

A release candidate must pass all of the following from a clean checkout, followed by the gated
live smoke test in [docs/RSI_HANDOFF.md](RSI_HANDOFF.md):

```bash
cargo fmt --check
cargo check --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

With `just` installed, `just verify` runs the first four checks and `just release` additionally
builds the locked release binary.

The source fingerprint is deterministic drift detection, not a cryptographic integrity or
anti-tamper boundary. Production operation still requires the path, secret, scope, clean-host,
and human-review guards described below.

## Everyday commands

```bash
cargo fmt --check
cargo check --all-targets --locked
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```
