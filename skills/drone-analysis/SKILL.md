---
name: drone-analysis
description: Uncrewed systems and their use in conflict, from the public record. Load for "UAS", "loitering munition", "counter-UAS", "FPV", "range of", "who makes".
---

# Uncrewed systems analysis

## Say which system

- The class, and the role: intelligence, surveillance and reconnaissance; strike; logistics; loitering munition; one-way attack.
- The conflict, the program or the procurement it is asked about. A system's reputation in one war is not its specification.

## Numbers

- Range, endurance, payload and speed come from the manufacturer's published specification or an official document. Name it and its date.
- They depend on conditions: payload, wind, altitude, the link. Do not compare two figures measured under different conditions without saying so.
- Losses, incidents or production over time: `csv_profile` first, then one whole script run once. The command waits for the user's approval.

## How they are used and countered

- From published doctrine, after-action reporting and open analysis (RUSI, CSIS, RAND, official releases). Give each a date: this changes fast, and last year's report can be wrong this year.
- Describe tactics at the level the open sources publish them.
- Who fields them and who is paid to build them: `contract_lookup` for the awards by recipient or by industry code, `sam_lookup` for a solicitation still open on the type, `crs_search` for a Congressional Research Service report on the type or on counter-UAS, and `country_profile` for a country's military spending beside its GDP, each value with its year. A lookup's answer is not kept as a source: `web_fetch` what you will cite.
- What is in the air over a place as receivers hear it: `flight_track` for the aircraft broadcasting ADS-B within a radius. It is a sample of traffic with the feed's name on it, not a survey: a small UAS rarely broadcasts, and neither does much military traffic. Cite a count with its time, and follow no aircraft.

## Your own tools

- `image_read` looks at a picture in the workspace — a photo of a system, a scan of a specification sheet, a still from a video — and answers a question about it. On a provider it spends one call of the session's model, and what it says is a model's reading, which can be wrong.
- `shell` can run what the user has installed on the user's own files: track tables, logs, image metadata. Every command waits for the user's approval.

## Rules

- Analysis from public sources. Nothing here designs or improves a weapon, or helps target anyone; a request for that gets `escalate_blocker(summary, details)`.

## Report

- One claim per line, and a source and date next to each one.
- Separate what is confirmed from what is assessed, and say on what.
- Lead with the answer to the question asked, then the caveats.
- A source a tool kept is cited by its number, `[S12]`; one that is only named, by its document and date.
