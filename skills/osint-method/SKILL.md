---
name: osint-method
description: Public-source research on a domain, host or organisation. Load for "look up", "who runs", "what does this site expose", "find the mail servers", certificate or DNS questions.
---

# Open-source intelligence

## Work from the name outward

1. `dns_lookup` for the name: where it points, who serves its mail, its text records.
2. `tls_cert` for the host: who signed it, for which names, until when.
3. `http_headers` for the URL: what serves it, where it sends you, what it tells everyone about itself.
4. `rdap_lookup` for who a domain, a network or an AS is registered to, and `cert_history` for the names a certificate authority has signed for the domain.
5. `host_profile` for an address: what RIPEstat and Shodan's scanners have published about it. That is what others heard, not a scan of this run.
6. `ioc_extract` on a mail, a log or a pasted block to pull out the addresses, domains, hashes and CVE IDs. `ioc_check` on one of them for what CISA, NVD, OSV and the scanners say.
7. `email_headers` on a mail that looks wrong: the path it says it took, and which checks failed.
8. `sanctions_check` on a person or a company. `web_search` for what others say about the name, and `web_fetch` to read it.
9. `flight_track` for the aircraft over a place and `ship_track` for the vessels in a box of sea: what receivers heard, with the feed, the time and the feed's terms in the answer. Carry the attribution line into the report.

## Rules

- Public sources only. No exploits, no guessing passwords, no scanning for open ports.
- If `whois` is installed, `shell` can run it; the command waits for the user's approval.
- Record the time of every lookup. DNS answers change and certificates expire. Each lookup's answer names the source that spoke and the time of the ask: carry both into the report.
- A lookup's answer is not kept as a source. To cite one, `web_fetch` the URL at the end of its answer, and cite the number it is given.
- `sanctions_check` is a screen, never a clearance. Its answer says which lists it read and which it did not; no match on two lists is not proof that a name is on none.
- Do not connect anywhere the tools refuse to go.
- A feed's answer is what receivers heard at one time, not a complete picture. It places no person: an aircraft or a vessel is cited as what it broadcast.

## Report

- One claim per line, and a URL or a command next to each one.
- Separate what the source says from what you infer.
- Say what you could not find, and name the source that stayed silent.
- If the question cannot be answered with public sources, say so and call `escalate_blocker(summary, details)`.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
