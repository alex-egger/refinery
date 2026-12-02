run:
	cargo run --release --locked

verify:
	cargo fmt --check
	cargo check --all-targets --locked
	cargo clippy --all-targets --locked -- -D warnings
	cargo test --locked

release: verify
	cargo build --release --locked

proofpatch-bench:
	cargo run --locked -- proofpatch bench benchmarks/proofpatch/suite.toml

lab-test:
	cargo test loop_lab

lab-smoke:
	cargo run --locked -- lab run benchmarks/loop-lab/suite.toml --candidate benchmarks/loop-lab/cheap.toml
