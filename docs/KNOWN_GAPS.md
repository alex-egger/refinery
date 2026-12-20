# Known gaps

The rest of this repository makes jokes; this page makes lists. What follows is what refinery
does not do, where it fails open, and what it cannot promise, and it lives in its own file so
that trimming it for space is never a temptation.

- **The gate covers the session you are talking to, and nothing under it.** Every tool a terminal
  session calls asks first. A subagent's own calls do not: they run under the launch you approved
  when it was delegated, inside its worktree and tool policy. A run with no one to ask, such as the
  headless swarm CLI, goes as it did before.
- **The workspace confinement is not an OS sandbox.** File tools resolve every path through the
  canonical workspace root and refuse to leave it, and a secret-path policy keeps credential files
  out of reach, but that is path canonicalization and policy checks, not landlock, seccomp or
  namespaces. `shell` is not confined at all: it runs a command with your own privileges, which is
  why it asks every time.
- **What refinery fetches for a model cannot reach this machine.** `web_fetch`, `feed_read`,
  `watch` and the pages behind `docs_search`, `wayback_fetch` and `datasheet_lookup` refuse a
  host that is, or resolves to, a loopback, private, link-local or reserved address, on the first hop
  and on every redirect; the cloud image download has the same rule. None of them uses a proxy, so
  a proxy cannot hide where they go, and none of them can read a server on your own machine. A tool
  that reads a configured source goes wherever the configuration points, private addresses included.
  MCP servers are off at launch; the built-in set is pinned to exact versions. A configured server
  runs the command its entry names, wherever that goes, and one named by the repository's own
  `.env.toml` waits for you before it runs.
- A saved note is the model's word for it. Nothing checks a note before it goes in front of a later
  prompt beyond the warning that it may be stale, and the file holds the notes in plain text, and
  the conversations too, prompts and answers as they were said, with a key of the run taken out and
  nothing else. Anyone who can read that file can read what was said; `[memory] conversations =
  false` saves none from then on, and what was saved before stays until `/resume forget <id>`
  removes it.
- The USD budget cap sees only what the provider prices, so it still fails open, but no longer in
  silence: a call with no reported cost is kept in the ledger as unpriced and counted, the first one
  in a run on a hosted model is called out once, and every dollar total names the calls it leaves
  out. The cap cannot count what it is not told.
- A subagent's whole run has no timeout, only a deadline on each request to the model: a reply that
  sends nothing for ten minutes is given up (`reply_timeout`), and the run is asked once more and
  then fails. The stream watchdog pauses while a tool runs. The HTTP clients are bounded: the tools'
  two stop at thirty seconds, a download that sends nothing for a minute is tried again, and the
  cloud image call stops at three minutes.
- The Refinery verifies by running the workspace's own `cargo test`. It cannot verify a non-Cargo
  repository. A worker's commit is always checked against its task's `touch_paths`, and one that
  reaches past them escalates instead of moving on; a subagent that is not a Convoy task has no
  paths to be checked against.
- The image engine has builds for Linux on x86_64 (glibc 2.38 or newer), Apple silicon, and Windows
  on x86_64, with none for an Intel Mac or for Linux on Arm; the model engine has none for an Intel
  Mac. Only the Linux builds have been run here; the others come from the same pinned releases,
  unchecked. An image's price is on its result line and on the call's row in the ledger, though the
  session's dollar total and the cap still do not see it, and the cloud path was rehearsed against a
  stand-in rather than a paid API.
- **Some sites refuse scripts.** A page that answers a browser and not a script comes back as a
  sentence that says so, with the way around it that refinery has (save the page and add it to the
  library), and refinery does not work around a block.
- **Screening is not a clearance.** `sanctions_check` answers match, possible match or no match
  against the lists it names, and never "cleared"; a list it did not read is named as not read.
- **A game is not a forecast.** A wargame's sides argue from the givens a scenario states, and
  unless the scenario says otherwise they are one model arguing with itself; the referee is you, or
  with `/game auto` a leaf that rules the move as argued, and the check on all of it is you.
- **The host audit is the machine telling on itself.** A compromise at the kernel level can hide
  from every check a machine makes of itself, and no run of `host_audit` calls a machine clean;
  what it finds, you decide on.
- **A feed is what receivers heard.** `flight_track` and `ship_track` show what ADS-B and AIS
  receivers reported: an aircraft or a vessel out of range of every receiver, or transmitting
  nothing, is not in the picture, and each feed's terms travel with the answer.
- **Most failures are still known by their sentence.** Every error keeps what caused it and
  carries a kind to the model, but one written as a sentence is `other` unless an I/O error
  underneath says otherwise: a timeout of an HTTP client or a database is still known by its words,
  not its type.
- **A killed run's leftover processes are only cleaned up on Linux.** The process group a task's
  tool starts is recorded so the next start can end what a killed session left behind, and that
  record is read from `/proc`. macOS has no `/proc` and Windows has no process group, so on those
  two nothing is recorded and nothing is ended: a group a killed run left behind stays until it
  ends on its own. A timeout still ends the tree it started.
