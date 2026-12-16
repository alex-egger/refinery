# Security

refinery runs commands on your machine, holds API keys, fetches URLs and writes files. If you find
a way to make it do something its user did not agree to, please report it privately rather than in
a public issue.

## Reporting

Use GitHub's private vulnerability reporting (Repository → Security → Report a vulnerability) if it
is enabled here. If it is not, email the maintainer at the address in this repository's commit
metadata.

A useful report says what you did, what you expected, what happened instead, the commit or version,
and the platform. A proof of concept that runs against a clean checkout is worth far more than a
description.

No response time is promised. This is a one-person project: an acknowledgement is likely, a fix
date is not something that can be committed to in advance.

## What is most interesting here

- **Path confinement.** Every filesystem tool resolves through the canonical workspace root. A way
  to read or write outside it — through symlinks, not-yet-created targets, or a path the resolver
  mishandles — is in scope.
- **Secret handling.** Keys are read from the environment, the env files in the current directory
  and its parents (`.env`, `.env.local`, `env.toml`, `.env.yaml`, …), the project's `.env.toml`
  and the user config — under refinery's own names and under providers' own (`GROQ_API_KEY` and
  the like). A path that prints one, sends one somewhere it did not belong, or lets a tool read
  a credential file is in scope.
- **The approval gate.** A tool call that runs without the answer it was supposed to wait for is in
  scope.
- **The cargo command line.** The `filter` of `cargo_test` and `cargo_verify` is the only
  model-chosen text that reaches a cargo command line, and it is judged at that one place: it must
  be the name of a test, or part of one, as `cargo test` takes it after `--`. A filter that carries
  an option, whitespace, `=`, a quote or a control character is refused before cargo starts, so it
  cannot rewrite what runs the tests. Any other way to reach cargo's own arguments is in scope.
- **Outbound fetches.** `web_fetch`, `feed_read`, `watch` and the lookups refuse loopback, private,
  link-local and reserved addresses on the first hop and on every redirect. A way through that is
  in scope.
- **Anything that reaches the network without being asked.**

## Documented limitations, not vulnerabilities

These are published in the README's [Known gaps](README.md#known-gaps) and are known:

- A subagent's own tool calls do not ask; they run under the launch you approved. In a run with no
  interactive session, every tool but `shell` proceeds without asking.
- Workspace confinement is path canonicalization and policy checks, not an OS sandbox. `shell` runs
  with your own privileges.
- The USD budget cap sees only what the provider prices, so it still fails open. It no longer
  does so in silence: a call with no reported cost is kept in the ledger as unpriced, said once
  for a hosted model, and counted beside every dollar total.

## What a kept grant is

`/permissions always <tool>` writes a grant into `<git-common-dir>/loop/permissions.json`, beside
the Convoy state, and every start there reads it back into the rules. The file holds tool names and
nothing else — never a key, never an argument, never a path — and a file that cannot be parsed is
refused by name rather than half-applied. `shell` is never kept, in the file or by any other means:
a command is arbitrary, so no command is greenlit for all time. The file sits inside the git
directory itself, so it is never part of a clone's tree and never committed, and it never leaves
the machine with the workspace.

## Accepted advisories

`cargo audit` runs in CI with one advisory ignored: **RUSTSEC-2026-0187**, lopdf 0.31.0, reached
only through printpdf 0.7, which refinery uses to *write* PDFs it has generated itself. The reader
of untrusted PDFs is pdf-extract, on lopdf 0.42. printpdf has no compatible upgrade: 0.13 is a
rewrite that pulls in `rust-fontconfig`, a C library, which would break the "only `aws-lc` and
SQLite are C" build. The ignore is revisited when printpdf ships an upgrade that keeps that
property.

## The TLS in the build

Every HTTPS connection refinery makes goes through rustls on `aws-lc-rs`, the provider rustls
leads with and the only one of its two that supports post-quantum key exchange. The other is
`ring`, whose default provider rustls has deprecated since 0.23.48 for want of it. The library
is built from its own source in every build, so the binary needs no crypto library from the
system: `.cargo/config.toml` keeps `aws-lc-sys` from linking one it may find installed.
