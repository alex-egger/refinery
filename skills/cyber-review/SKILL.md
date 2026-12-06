---
name: cyber-review
description: Whether a system is vulnerable, and what it exposes. Load for "CVE", "is this vulnerable", "hardening", "800-171", "scan results", "what does this host expose".
---

# Cyber review

## Name the system

1. What it is: versions, dependencies, what it talks to. `read_file` and `grep` on the manifest, the lock file and the configuration.
2. What it runs on, and who can reach it. For a host, `dns_lookup`, `tls_cert` and `http_headers` say what it publishes about itself, and `host_profile` says what RIPEstat and Shodan's scanners have heard about its address.
3. An export the user has (a dependency list, a scanner's CSV): `csv_profile` before anything else.

## The advisory

- `ioc_check` on a CVE ID gives the NVD record (when it was published and last modified, the CVSS vector as its source rated it, the weaknesses), whether CISA's known-exploited list names it and since when, and the versions that fix it. On an address or a hash it gives what the scanners published. It reports; whether the system is exposed is yours to say.
- Find the vendor advisory as well. Record the ID, the date it was published, whether it is known to be exploited, and the version that fixes it.
- A lookup's answer is not kept as a source. To cite one, `web_fetch` the URL at the end of its answer, and cite the number it is given.
- `advisory_lookup` reads one advisory in full. By a CVE ID it gives when CISA's known-exploited list added it, the score as its source rated it, the weaknesses, the products affected and the versions that end the range, and the references. By words it gives the known-exploited entries of any date and NVD's newest in the days asked (120 at most), with a mark on those on the list. What a vendor fixed is in the vendor's advisory: `web_fetch` it.
- `attack_lookup` gives a technique's tactics, platforms, summary and mitigations by its ID (`T1059.001`), or every technique whose name holds the words asked. ATT&CK describes behaviour; which behaviour occurred on this system is yours to evidence.
- "Vulnerable" means the version matches. "Exploitable" means the configuration lets the weakness be reached. Report the two apart, and say why for the second.
- A severity is the source's rating. Name it as such; do not rate it again.

## Your own tools

- `shell` can run a scanner that is installed: `nmap`, `nuclei`, `semgrep`, `grype`, `trufflehog`, `whois`. Every command waits for the user's approval, so make each one worth approving.
- Only on what the task names as the user's own, or asks to have reviewed. A host the task does not name is not touched: say so and call `escalate_blocker(summary, details)`.
- Read a scanner's own help before its flags. Record the exact command next to each finding, so that it can be run again.
- A scanner that is not installed: say which, and what it would have told you.

## Rules

- Defensive work on the user's own systems. Public sources only.
- No exploit code, no guessing credentials, no scanning a third party.

## Controls and hardening

- A fix names the version to move to, or the setting to change, and where.
- Map to a framework when the task asks for one (NIST 800-171, CIS Controls, MITRE ATT&CK for the technique), and say which version of it.

## Report

- Lead with what is reachable, not with the longest list.
- Each finding: its ID, the evidence, the severity as rated, and the fix.
- Say what could not be checked, and the scanner or the access that was missing.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
