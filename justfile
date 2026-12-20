run:
	cargo run --release --locked

verify:
	cargo fmt --all --check
	cargo check --workspace --all-targets --locked
	cargo clippy --workspace --exclude refinery-legacy-matrix-wargame --no-deps --all-targets --locked -- -D warnings -D clippy::unwrap_used -D clippy::expect_used -D clippy::literal_string_with_formatting_args
	cargo test --workspace --locked

release: verify
	cargo build --release --locked

# Windows, compiled and linted from Linux: the check the workflow's `windows-gnu` job runs,
# for a machine that has the mingw cross compiler (`mingw-w64-gcc` on Arch, `mingw-w64` on
# Debian). It says a line does not compile in a fraction of the time a Windows runner takes.
windows:
	rustup target add x86_64-pc-windows-gnu
	CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc \
	CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
	cargo clippy --keep-going --workspace --exclude refinery-legacy-matrix-wargame --no-deps --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings -D clippy::unwrap_used -D clippy::expect_used -D clippy::literal_string_with_formatting_args

# The window: Blitz is an optional dependency behind the `blitz` feature its binary requires,
# so the gate (`verify`) runs the gui crate without it, and a build of the window is a command
# of its own.
gui:
	cargo build -p refinery-gui --features blitz --locked
	@echo "the binary is target/debug/refinery-gui"

# The same window built the way a download is (`release`). It takes longer to build than `gui`,
# and it is the one to open to use the window; the debug build is what the checks run.
gui-release:
	cargo build --release -p refinery-gui --features blitz --locked
	@echo "the binary is target/release/refinery-gui"

gui-verify:
	cargo check -p refinery-gui --features blitz --all-targets --locked
	cargo clippy -p refinery-gui --features blitz --all-targets --locked -- -D warnings -D clippy::unwrap_used -D clippy::expect_used -D clippy::literal_string_with_formatting_args
	cargo test -p refinery-gui --features blitz --locked

# The window's check drives the real binary with a session behind it: in a network namespace of
# its own, against a chat-completions server in the same namespace, with a file taking the steps
# a person at the window would take. The window really opens, twice, for a few seconds each, on
# the desktop of whoever runs this, so it needs a display; like the checks below it stays
# outside `cargo test` and the gate. A debug build will do.
gui-smoke: gui
	#!/bin/sh
	set -eu
	scratch="$(mktemp -d "${TMPDIR:-/tmp}/refinery-smoke-gui.XXXXXX")"
	trap 'rm -rf "$scratch"' EXIT INT TERM
	python3 -B smoke/smoke_gui.py target/debug/refinery-gui "$scratch/gui"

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
