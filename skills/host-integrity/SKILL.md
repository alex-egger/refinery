---
name: host-integrity
description: Whether this machine shows signs of being compromised, read layer by layer from what it tells about itself, and never a proof that it is clean. Load for "is my machine compromised", "what is listening", "suspicious process", "persistence check", "before I trust this laptop again", "audit my machine".
---

# Host integrity

## Name the question

1. One of three: a look at this machine as it stands; a check after something odd (a process, a file, an address, a log line); or a look before something (a new machine, a loaner back, after a trip). Say which, with the date.
2. Say first what no run can show: a compromise at the kernel level can hide from every check the machine makes of itself, and no run of this method calls a machine clean. Every finding is the machine telling on itself.
3. The look is of this machine only. Another host is not read, scanned or probed, and nothing here runs an exploit or a scan against anything.

## The look, layer by layer

1. `host_audit summary` first: the flags of the quick layers in one answer. Then the layers it flags, in full, one call each.
2. What listens that nothing installed explains: `listeners` first, because whatever runs for someone else has to talk. A listener with no installed package behind it, or one bound to `0.0.0.0` where only a local port was expected, is named and then explained by the process behind it.
3. What starts by itself and was added recently: `persistence`, whose table is newest first for that reason. A systemd unit, a cron line, a key, a preload entry, a start-up file with a line that fetches a script and runs it — each with its time, so what landed this week stands next to what has been there for years.
4. A process running from a temporary directory, from a home, or from a file that is gone: `processes` flags exactly those, and every flag is followed until it is explained by something installed or named as unexplained.
5. An account, a key or a certificate nobody added: `accounts` for the login shells, a second uid 0, the groups that are power over the machine; `trust` for the anchors added by hand, the hosts lines that are not this machine, the nameservers, and any proxy or verification-off variable — this harness sends keys over TLS, so a root certificate nobody remembers adding is the first thing to name.
6. What was changed lately and what runs as root: `changes` for the files under the system's own places, `boot` for a kernel older than the one installed, a module loaded from somewhere else, and `packages` for a file that differs from what the distribution signed.
7. `logins` closes the look: who came in, from where, when, and who is still on.

## A suspicion

1. A file: its hash, whether a package owns it, its times, and what `ioc_check` and the public sources publish about it. `read_file` reads it only if its kind is known to be text and nothing in it is a credential; when in doubt, name it and stop.
2. A process: its executable as `host_audit processes` shows it, its parent chain, its open files. Where the tool cannot see (another account's files), say so, and name the `shell` command that would, for the user to run and hand back.
3. An address: which process talks to it and since when, and what `ioc_check` publishes about it. The registration lookups are not in this pack, so who an address is registered to is unknown here: say what is unknown rather than guess.
4. A log line: what the journal holds around it, where this account may read the journal; elsewhere the sentence that says so, with the command to run by hand.
5. Then `attack_lookup`: the technique a finding matches, and the telemetry it should have left somewhere else — a scheduled task, a run key, an auth log, a shell history the machine keeps — and go look for that, with `host_audit`, before concluding anything.

## The scanners this machine has

- Each by its own command through `shell`, quoted with its conditions, every command waiting for the user's approval as it does: ClamAV (`clamscan`), rkhunter (`rkhunter --check --skippasswordchecks`), chkrootkit, Lynis (`lynis audit system`), AIDE where a baseline was made before the doubt — without that baseline, AIDE answers nothing about now, and says so.
- A scanner's "nothing found" is its own instruments' answer, not a clearance; quote the conditions next to it, and say what it does not look at.
- A scanner that is not installed: say which, and what it would have told you.

## Other systems, by `shell`

- macOS and Windows, the read-only commands for each layer — the `lsof`, `ps`, `launchctl`, `netstat`, `schtasks` families — each one waiting for the user's approval as every `shell` command does, and each named before it is run.

## What "clean" means here

1. Every layer either saw nothing out of the ordinary or named what it saw. That is the whole of what a run can say, and no match is not a clearance.
2. For a serious finding, the independent check is named: boot from media verified by its checksum and read the disk from there, or reinstall; and any credential that may have been readable to something that should not have had it is rotated, from another machine, named by kind and never by value.
3. The user decides every removal: the report names the finding, the command that would confirm it, and the options; nothing is killed, disabled or deleted here.

## Sources and citations

- What `web_fetch` keeps is a source with a number: cite it as `[S12]`. `advisory_lookup` reads a vulnerability in full, `attack_lookup` gives a technique its tactics and mitigations, `ioc_check` says what the public sources publish about an indicator, and a lookup's answer is cited by the URL at the end of it when it is fetched.
- The machine's own answers are cited by the layer and the time of the run: "host_audit persistence, asked 2026-12-06T02:03Z".

## Rules

- This machine only. Defensive only.
- It changes nothing: the finding and the options are named, and the user runs what they choose, one command at a time.
- It prints no secret: no process environment beyond the trust layer's named variables, no key file, no `.env*`, no credential store, no shell history.
- No exploit code, and no scan of another host.
- Public sources, cited. A finding is not a verdict, and no run calls a machine clean.

## Report

- The answer first: what the run saw, in a line, and the layers that stand out.
- Each finding: the layer that saw it, the evidence, the time, and what would confirm or clear it — with the command, for the user to run.
- Say what could not be read, and what no run of this method can show.
- End with the sentence that keeps the reading honest: this is the machine telling on itself, and no run of it calls a machine clean.
