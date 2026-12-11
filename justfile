run:
	cargo run --release --locked

verify:
	cargo fmt --all --check
	cargo check --workspace --all-targets --locked
	cargo clippy --workspace --all-targets --locked -- -D warnings -D clippy::unwrap_used -D clippy::expect_used
	cargo test --workspace --locked

release: verify
	cargo build --release --locked

proofpatch-bench:
	cargo run --locked -- proofpatch bench benchmarks/proofpatch/suite.toml

lab-test:
	cargo test loop_lab

lab-smoke:
	cargo run --locked -- lab run benchmarks/loop-lab/suite.toml --candidate benchmarks/loop-lab/cheap.toml
