---
name: osint-method
description: Public-source research on a domain, host or organisation. Load for "look up", "who runs", "what does this site expose", "find the mail servers", certificate or DNS questions.
---

# Open-source intelligence

## Work from the name outward

1. `dns_lookup` for the name: where it points, who serves its mail, its text records.
2. `tls_cert` for the host: who signed it, for which names, until when.
3. `http_headers` for the URL: what serves it, where it sends you, what it tells everyone about itself.
4. `web_fetch` and `docs_search` for what others say about it.

## Rules

- Public sources only. No exploits, no guessing passwords, no scanning for open ports.
- If `whois` is installed, `shell` can run it; the command waits for the user's approval.
- Record the time of every lookup. DNS answers change and certificates expire.
- Do not connect anywhere the tools refuse to go.

## Report

- One claim per line, and a URL or a command next to each one.
- Separate what the source says from what you infer.
- Say what you could not find, and name the source that stayed silent.
- If the question cannot be answered with public sources, say so and call `escalate_blocker(summary, details)`.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
