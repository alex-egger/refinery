---
name: rust-review
description: Reading a Rust crate and saying what is wrong with it: ownership and lifetimes, error handling, unsafe, concurrency, dependencies and speed, each with the change that would fix it. Load for "Rust", "borrow checker", "lifetime", "unsafe", "clippy", "Send".
---

# Rust review

## Read the crate before its code

1. The manifest: the edition, the features, the minimum supported Rust version, and each dependency with its version. `inspect_crate` for the dependencies, `read_file` for `Cargo.toml`.
2. What the compiler and the linter already say: `cargo_check` for the errors, then `shell` for `cargo clippy --all-targets` on the workspace the task names as the user's own. The command waits for the user's approval. Quote the message next to the finding.
3. Then the crate itself: `read_directory`, `file_outline`, `code_context`, `find_symbol` and `grep` for where a symbol is defined and everywhere it is used.

## Ownership and lifetimes

1. Say which borrow lives how long, and which path ends it. The compiler's message is the evidence; the explanation is yours.
2. Prefer the change that removes the conflict: take ownership where the value is not used after, borrow where it is, index into a collection or split it instead of holding two handles to it, `Rc` and `RefCell` where sharing is real. A lifetime annotation is the last resort, and a clone is a cost: name it.

## Errors and panics

1. A `Result` at every boundary a caller can reach. A panic for a broken invariant only, with the invariant stated.
2. An `unwrap` or an `expect` outside a test or a proven invariant is a finding. Say what the error path should return.
3. A library's error type is part of its API: one enum for what can go wrong there, and `anyhow` kept to applications.

## Unsafe and concurrency

1. Every `unsafe` block needs a `SAFETY:` comment that says which invariant the caller upholds. List them, and for each say whether a safe way exists.
2. `Send` and `Sync`: say what crosses a thread, and what a guard or a raw pointer keeps from crossing.
3. Async: a lock guard held across an `.await` is a finding. A future that must be `Send` and is not is a finding. Work that blocks goes to `spawn_blocking`.
4. `cargo_test` for the tests, and `shell` for `cargo miri run` when the task asks for a check of unsafe code and the tool is on this machine. Each command waits for the user's approval.

## Dependencies and speed

1. A dependency is a supply-chain decision: its version, its licence, its maintenance and what it pulls in. Say so for each one suggested, and suggest none from a source that was not read.
2. Measure before changing: a timing in the crate's own tests, or a benchmark it already has.
3. Then the usual: an allocation in a hot loop, a `String` where a `&str` would do, an iterator chain against an index, a `Vec` with no reserve. No `unsafe` for speed without a benchmark that shows the need.

## The build chain of a change

1. Define, design, source, assemble, test and deploy: the industrial loop, and a crate runs it too. Place each finding on it: a requirement nobody wrote down (define), a design that cannot hold (design), a dependency that is unmaintained, yanked or unlicensed (source), a module boundary, a trait or a feature flag that does not compose (assemble), a test that would not catch it (test), a release, a version or a compatibility promise at risk (deploy).
2. The loop's rule: stay open while the design is still being learned, lock only when a change has earned a release, and reopen cheaply. A finding that would reopen a locked design ranks above one that would not, and its fix is the smallest change that keeps the next one cheap.
3. For the change you recommend, say what it has to reach before it is done, as a factory change reaches the bill of materials: the call sites, the tests, the documentation, the changelog.

## Sources and citations

- The reference, the book and the API guidelines: `docs_search` finds a page and `web_fetch` reads it. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- A diagnostic's text and the command that produced it are the citation for a finding.
- What was fetched before: `source_search` finds it and `source_open` reads it.

## Rules

- Public material only. Where an answer would need non-public material, say so and call `escalate_blocker(summary, details)`.
- The code under review is the user's own, as the task names it. A command runs in that workspace and nowhere else.
- No edit is made here. The change is written out for the engineer who applies it.

## Report

- Findings ranked: unsound, then a bug, then the API, then speed, then style. One per line: `path:line`, what is wrong, and the change.
- Each finding with its evidence: the compiler's message, the line, or the benchmark.
- Each finding on the build chain: the stage it belongs to, and whether its fix reopens a locked design or not.
