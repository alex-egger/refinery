# The host audit

`host_audit` is a tool that reads the machine refinery runs on, layer by layer, for what should
not be running, listening or starting on its own. One rule holds over the whole of it, and every
answer the tool gives ends with it: this is the machine telling on itself. A compromise at the
kernel level can hide from every check a machine makes of itself, and no run of this tool calls
a machine clean. A page that names the tool carries that rule, and so does this one.

## What it does and refuses

The tool reads `/proc` and the filesystem itself where it can, and otherwise runs one of eight
system commands — `systemctl`, `last`, `journalctl`, `mokutil`, `pacman`, `rpm`, `debsums`,
`arch-audit` — each by absolute path, each with a timeout, in a cleared environment: `LANG=C`
and nothing else inherited but the variables one command names as its own. No command reaches
the network.

It changes nothing: no file is written, nothing is killed, disabled, removed or chmod-ed, and it
never runs `sudo`. It never prints a secret: it does not read a process's environment (the one
exception is the handful of named proxy and certificate variables the `trust` layer reads, with
any credentials cut out), a private key, a `.env*` file, a credential store or a shell history.
A configuration file is shown by path, size and time, never by content — except the few whose
whole content is the finding: `/etc/ld.so.preload`, `/etc/hosts`, `/etc/resolv.conf` and the
kernel's command line. A process is its executable, its account and its start time; a command
line is not shown.

What it reads goes to the model that called it and nowhere else, so a session on the local model
keeps the audit on the machine. On macOS and Windows the layers are not read: every action
answers one sentence naming the `shell` command that does the same read there, each of which
waits for your approval like any `shell` call, and stops.

## The ten layers

`host_audit(action)` reads one layer a call. `days` names a window for `changes`, 1 to 30, three
by default.

| Action | What it reads |
| :--- | :--- |
| `listeners` | What listens, on which address and port, and what connects out, by remote address. The socket tables of `/proc/net` are read directly, so no command runs; a socket belongs to a process through its inode, where this account may read its file descriptors, and another account's listener is named as needing root. |
| `processes` | Every process: pid, account, where its executable points, when it started. Flagged: an executable under `/tmp`, `/dev/shm`, `/var/tmp`, `/run/user` or a home directory, and one running from a file that is gone. |
| `persistence` | What starts by itself, newest first, so what landed this week stands next to what has been there for years: systemd's enabled units and timers, cron, `/etc/ld.so.preload`, shell start-up files, `authorized_keys`, `sudoers.d`, desktop autostart entries, and the directories out-of-tree kernel modules land in. |
| `accounts` | The accounts with a login shell, every account with uid 0, and who sits in the groups that are power over the machine. `/etc/shadow` is not read at all, and is named as not readable without root. |
| `boot` | The kernel running against the newest installed, the kernel's command line, Secure Boot's state and lockdown, and the loaded modules that do not come from the kernel's own directory. A module is named, never touched. |
| `logins` | The last logins and whether they are still on, what the journal holds of ssh over the last week, and the two lines of `sshd_config` that matter. An accepted login names who came in, from where, when — never a password or a key. |
| `changes` | Files changed in the last few days under the places the system puts its own files, and every setuid or setgid file, flagged when its owner is not root or no package owns it. The walk is bounded, so a slow disk cannot hold the answer. |
| `trust` | Certificate anchors added by hand, the `/etc/hosts` lines that are not this machine, the nameservers, and this process's proxy and certificate variables. A root certificate nobody remembers adding is named — this harness sends keys over TLS — and a variable that turns TLS verification off is a finding of its own. |
| `packages` | The distribution's own integrity check, quoted with its conditions: `pacman -Qkk` and its foreign packages on Arch, `debsums -c` on Debian where it is installed, `rpm -Va` where `rpm` is, and `arch-audit` for installed packages with known vulnerabilities. Nothing is repaired and nothing reaches a mirror: the checks read what is installed and stop. |
| `summary` | The flags of the quick layers — `listeners`, `processes`, `persistence`, `accounts`, `boot`, `trust` — in one answer, without the full tables. The three fuller calls, `logins`, `changes` and `packages`, are named, not run. |

A layer's answer is a header with its counts, a table capped at thirty rows with the rest
counted, flagged rows first and marked `! `, and two closing lines: what the layer could not
read within what this account may read, with the command that would, and the sentence that keeps
the reading honest. A command that is not installed is named as absent; one that ran past its
timeout says so and names itself as it would be typed, for you to run by hand.

## `/audit`, and the blue-team analyst

The `blue_team` specialist (aliases `blueteam`, `blue`, `defender`, `host_defense`,
`host_integrity`, `soc`) is a read-only analyst whose pack is built around the tool: the audit
itself, `attack_lookup` to give a finding its technique, `advisory_lookup`, `ioc_extract`,
`ioc_check` and the public web to read what is published about one, the file readers for what a
finding points at, and `shell` for a scanner that is already installed — one command the user
approves at a time. Its method is `host-integrity`
([docs/SKILLS.md](SKILLS.md) carries it in full).

`/audit [layer…] [question]` runs that specialist as a background job: the layers named are
where the run starts, the rest of the line is its question, and none named is the standing look
— `summary` first, then the layers it flags, one call each. The run is bounded at forty turns
and two dollars, and it writes its report to `audits/<date>-<hostname>.md` in the workspace.
The command's first line says where the reading goes: to the model on this tab, so a local model
keeps it here.

## What a finding is worth

Every finding is evidence the machine gave up about itself, and no finding is a verdict. The
method names what to do with one: the report states the finding with its evidence and its time,
the command that would confirm or clear it — for you to run, one at a time — and the options.
The user decides every removal; nothing is killed, disabled or deleted by a run of the audit.
For a serious finding, the independent check is named in the method: boot from media verified by
its checksum and read the disk from there, or reinstall; and any credential that may have been
readable to something that should not have had it is rotated, from another machine, named by
kind and never by value.

A scanner's "nothing found" is its own instruments' answer, not a clearance, and the same holds
layer by layer: every layer either saw nothing out of the ordinary or named what it saw, and
that is the whole of what a run can say.

## Where it is in the tree

The tool is `crates/tools/src/host_audit.rs`, one layer a file beside it; the specialist is one
entry in `crates/base/src/roles/specialists.rs` with its pack in `src/loop_v1/catalog/tool_pack.rs`; `/audit` is
`src/loop_v1/agent/commands/audit.rs`; the method is `skills/host-integrity/SKILL.md`.
