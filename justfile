run:
	cargo run --release --locked

verify:
	cargo fmt --all --check
	cargo check --workspace --all-targets --locked
	cargo clippy --workspace --all-targets --locked -- -D warnings -D clippy::unwrap_used -D clippy::expect_used
	cargo test --workspace --locked

release: verify
	cargo build --release --locked

# The three terminal checks in smoke/ drive the real binary through a pty, in a network
# namespace of its own, so they need a release binary, python3, and a user namespace
# (`unshare --map-root-user --net`). They stay outside `cargo test` and the gate for that reason.
smoke:
	#!/bin/sh
	set -eu
	binary="target/release/refinery"
	if [ ! -x "$binary" ]; then
		cargo build --release --locked
	fi
	scratch="$(mktemp -d "${TMPDIR:-/tmp}/refinery-smoke.XXXXXX")"
	trap 'rm -rf "$scratch"' EXIT INT TERM
	# One scratch a script: each counts what its own run kept in its own file. `-B` keeps
	# python's bytecode cache out of the tree.
	for script in smoke/smoke.py smoke/smoke_bell.py smoke/smoke_timeout.py; do
		echo "== $script"
		python3 -B "$script" "$binary" "$scratch/$(basename "$script" .py)"
	done

proofpatch-bench:
	cargo run --locked -- proofpatch bench benchmarks/proofpatch/suite.toml

lab-test:
	cargo test loop_lab

lab-smoke:
	cargo run --locked -- lab run benchmarks/loop-lab/suite.toml --candidate benchmarks/loop-lab/cheap.toml
