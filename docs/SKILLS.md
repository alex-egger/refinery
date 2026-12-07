# Skills

A skill is a method the model loads when a task calls for one: a folder with a `SKILL.md` that holds
two frontmatter lines and a way of working. It is not a prompt that is always on. The instructions
carry an index of what is installed, one line per skill, and a whole method goes in only when it is
loaded. A specialist starts with its own.

Forty-five come compiled in: forty are specialists' methods, one each, and five — `budget-walk`,
`matrix-game`, `white-cell`, `cyber-tabletop` and `red-team` — no role carries, loaded when the
work names them. This is the cyber review's, shortened:

```text
---
name: cyber-review
description: Whether a system is vulnerable, and what it exposes. Load for "CVE", "is this
  vulnerable", "hardening", "800-171", "scan results", "what does this host expose".
---

# Cyber review

## Name the system
1. What it is: versions, dependencies, what it talks to. `read_file` and `grep` on the manifest…
2. What it runs on, and who can reach it. For a host, `dns_lookup`, `tls_cert` and `http_headers`…

## Your own tools
- `shell` can run a scanner that is installed: `nmap`, `nuclei`, `semgrep`, `grype`, `trufflehog`,
  `whois`. Every command waits for the user's approval, so make each one worth approving.
…

## Rules
- Defensive work on the user's own systems. Public sources only.
- No exploit code, no guessing credentials, no scanning a third party.
```

The description does two jobs. It tells the model what the skill is for, and it carries the words a
request uses when the skill is wanted, so a question about a CVE finds `cyber-review` without the
model having to guess.

## What is built in

| Skill | Load it for | The method in a line |
| :--- | :--- | :--- |
| `data-analysis` | "analyse this data", "what drives X", "summarise this file" | `csv_profile` on every file first, then one whole script, run once |
| `quant-research` | "backtest", "Sharpe", "realised vol", "forecast", "drawdown" | Say what one row is, charge costs, fill on the next bar, walk forward |
| `osint-method` | "look up", "who runs", "what does this site expose", "find the mail servers" | Outward from the name: DNS, certificate, headers, then what others say |
| `defense-analysis` | "program of record", "budget request", "procurement", "force structure" | The primary document first, named with its fiscal year and page |
| `cyber-review` | "CVE", "is this vulnerable", "hardening", "800-171", "scan results" | Name the system, find the advisory, then the scanners on this machine |
| `drone-analysis` | "UAS", "loitering munition", "counter-UAS", "FPV", "range of" | Say which class and role; a figure with its source, date and conditions |
| `production-analysis` | "OEE", "first pass yield", "takt", "Cpk", "scrap rate" | Say what one row is; OEE in its three parts, with the ideal cycle time |
| `hardware-design` | "schematic", "datasheet", "BOM", "power budget", "tolerance stack", "DFM" | The requirement in numbers, the power and error budgets, then the trade study; the worst case, never the typical |
| `geopolitical-analysis` | "geopolitics", "what does X want", "sanctions", "escalation", "how likely is" | The record before the commentary, each actor's interest, capability and constraint kept apart, then scenarios with signposts |
| `legal-analysis` | "contract", "clause", "liability", "indemnity", "is this legal", "which law governs" | Not legal advice: jurisdiction and date first, the primary text quoted, and a lawyer named when one is needed |
| `cfo-strategy` | "runway", "burn rate", "P&L", "unit economics", "covenant", "should we hire" | Say which basis each figure is on and tie the books out, then the runway, the unit economics and the covenant headroom |
| `collection` | "find sources on", "what is known about", "research this" | A question becomes sub-questions; primary sources before commentary; a load-bearing claim has two independent sources, and every claim a date |
| `budget-walk` | a justification book, a program element, "walk this budget" | The appropriation, the budget activity, the program element and the line item, in then-year and constant dollars; no role carries it — a specialist loads it when it meets the book |
| `matrix-game` | "argue a move", "make your move", "wargame turn" | One move, four parts: intent, argument from the givens, the action a film would show, the outcome claimed and the assumption under it; no role carries it — a side of a wargame loads it when its scenario names it |
| `white-cell` | "rule a move", "referee a wargame", "white cell", "grade the move" | A ruling is about the move as argued: `ok`, `part` or `fail`, one reason a ruling, in words the table can be checked against; a referee does not play, scores no side, and improves no move. No role carries it — the `/game auto` leaf of a wargame runs under it |
| `cyber-tabletop` | "cyber tabletop", "detection game", "argue a red or blue move" | A side's move runs four parts on the scenario's own fictional system: the ATT&CK technique, the telemetry it would leave, the control that meets it or the gap it leaves, and what an analyst would see. No role carries it — a side of a cyber tabletop loads it when its scenario names it |
| `red-team` | "red team", "critique this plan", "what breaks this" | Four stances argue against a document the user owns — the adversary's strongest move, every assumption with its evidence, the second- and third-order effects, the steelman — each critique carrying its claims, its sources and what would answer it. No role carries it — `/redteam` runs four leaves under it, one stance each |
| `missile-analysis` | "cruise missile", "standoff", "MTCR", "TLAM" | The program of record as the public record has it; published figures with the conditions they were measured under |
| `defense-industry` | "who makes", "backlog", "contractor", "prime" | Who makes what from the filings and the releases; nothing it says is investment advice |
| `loitering-munitions` | "loitering munition", "kamikaze drone", "counter-UAS cost" | The families as published, a munition's cost against stopping it, with a source for both |
| `hunter-seeker` | "center of gravity", "critical vulnerability", "decisive point" | The other side's decisive point in a scenario or a historical case, the indicators that would show it, and lines of approach ranked with what would show each wrong |
| `aerial-platforms` | "aircraft", "sortie", "cost per flight hour", "availability" | A crewed aircraft's published performance with the conditions of every figure; missions, availability, cost per flight hour |
| `maritime-analysis` | "navy", "fleet", "shipbuilding", "chokepoint" | Platform classes, fleets and shipbuilding budgets, sea lanes and chokepoints, from the public record |
| `counterair-analysis` | "air superiority", "SEAD", "counter-air", "sortie rate" | The counter-air problem: defence layers, SEAD as doctrine describes it, the arithmetic of sorties and refuelling |
| `land-warfare-analysis` | "formation", "brigade", "doctrine", "logistics arithmetic" | Formations from public tables of organization, doctrine from open publications, and historical cases |
| `isr-analysis` | "collection plan", "ISR", "sensor coverage", "indications" | What each collection discipline gives and costs; a collection plan as a table, and indicators a watch can carry |
| `ci-analysis` | "counterintelligence", "insider risk", "advisory warning" | The threat as the public record documents it; it names no one a suspect on open evidence |
| `logistics-analysis` | "days of supply", "throughput", "supply chain", "lift" | Lift, throughput and days of supply from published rates, and the industrial base through public awards |
| `infrastructure-analysis` | "critical infrastructure", "grid", "water", "who owns" | An asset as its regulators and operators publish it: capacity, dependencies, the rules it answers to |
| `defensive-systems` | "air defense", "missile defense", "hardening", "counter-drone" | Protective systems by layer, as the public record has them |
| `radar-analysis` | "radar", "range equation", "band", "clutter" | A radar from published specifications and textbook physics |
| `sonar-analysis` | "sonar", "active", "passive", "sound path" | Undersea sensing from published specifications and textbook physics |
| `low-observables` | "stealth", "signature", "radar cross-section" | Signatures as the open literature has them, and what a published estimate of a reduction is worth |
| `rust-review` | "review this crate", "is this Rust sound" | A crate read and its faults named, each with the change that would fix it; no edit is made |
| `python-review` | "review this project", "is this Python sound" | A project read and its faults named, each with the change that would fix it; no edit is made |
| `small-arms-analysis` | "rifle", "small arms", "caliber", "adoption" | Small arms as the public record has them; nothing is designed |
| `munitions-analysis` | "ammunition", "ordnance", "artillery", "fact sheet" | Conventional ammunition at the depth of a published fact sheet |
| `tactics-analysis` | "doctrine", "how does X fight", "historical case" | Doctrine in its own terms, a historical case, and a side's move in a scenario |
| `aerospace-engineering` | "spacecraft", "airframe", "propulsion", "weights" | An aircraft or a spacecraft as its designer sees it, from published figures; no weapon is designed |
| `kill-chain-analysis` | "kill chain", "F2T2EA", "sensor-to-shooter" | The sensor-to-effector loop as doctrine describes it: each link's time against the window a target offers |
| `build-chain-analysis` | "build chain", "industrial base", "production line" | Define, design, source, assemble, test and deploy, and the loop back into the next revision |
| `arsenal-os-analysis` | "factory software", "MES", "execution system" | The software that runs a factory loop, as it is published |
| `incentives-analysis` | "incentives", "who benefits", "social engineering" | Who is paid, promoted or frightened into doing what; a campaign as indictments and advisories publish it. It profiles no person and drafts no message meant to deceive one |
| `first-principles-engineering` | "first principles", "start from the problem", "why is this slow" | A problem, or a piece of Python or Rust, taken apart to what must hold, and the smallest design that holds it, with the measurement that would prove it wrong |

Each one ends the same way: one claim per line with its source next to it, what is confirmed kept
apart from what is inferred, and what could not be checked said out loud.

## A specialist starts with one

Every specialist `delegate_task` takes is a read-only analyst, and each has a method compiled into
its preamble — the one list of them is `crates/base/src/roles/specialists.rs`: an entry a specialist,
with its names, its pack and its method. The cyber specialist's instructions read:

```text
You are a **Cyber Specialist** (canonical `cyber`; aliases `cyber_specialist`, `security`), a
read-only specialist at Depth 1/4.
 - You review a system's security from public advisories… You cannot edit files and must not
   delegate: `read_file` and `grep` read the code under review, … Every `shell` command waits for
   the user's approval.
 - For a blocking contradiction, call `escalate_blocker(summary, details)` instead of guessing.
 - On this machine: no scanner is on PATH (nmap, nuclei, semgrep, grype, trufflehog, whois).

# Method
(the whole `SKILL.md`, as above)
```

| Role | Aliases | Its method |
| :--- | :--- | :--- |
| `analyst` | `data_analyst`, `data-analyst`, `analytics` | `data-analysis` |
| `quant` | `quant_analyst`, `quant-analyst`, `financial_analyst`, `financial-analyst`, `finance` | `quant-research` |
| `osint` | `osint_specialist`, `osint-specialist` | `osint-method` |
| `defense` | `defense_specialist`, `defense-specialist`, `defence`, `military` | `defense-analysis` |
| `cyber` | `cyber_specialist`, `cyber-specialist`, `security` | `cyber-review` |
| `drone` | `drone_warfare`, `drone-warfare`, `uas` | `drone-analysis` |
| `manufacturing` | `manufacturing_specialist`, `manufacturing-specialist`, `industrial`, `production` | `production-analysis` |
| `hardware` | `hardware_engineer`, `electrical`, `electrical_engineer`, `ee`, `product_design`, `practical_engineering` | `hardware-design` |
| `geopolitics` | `geopolitical`, `geopolitical_analyst`, `international_relations`, `foreign_policy` | `geopolitical-analysis` |
| `legal` | `law`, `lawyer`, `attorney`, `legal_analyst` | `legal-analysis` |
| `cfo` | `accounting`, `accountant`, `cfo_strategist`, `controller`, `corporate_finance` | `cfo-strategy` |
| `collector` | — | `collection` |
| `missile` | `cruise`, `cruise_missile` | `missile-analysis` |
| `industry` | `weapons_manufacturer`, `contractor` | `defense-industry` |
| `loitering` | `loitering_munitions` | `loitering-munitions` |
| `hunter` | `hunter_seeker` | `hunter-seeker` |
| `aerial` | `aviation`, `aircraft`, `air` | `aerial-platforms` |
| `maritime` | `naval`, `navy`, `sea` | `maritime-analysis` |
| `air_supremacy` | `air_superiority`, `counterair`, `sead` | `counterair-analysis` |
| `land` | `ground`, `ground_warfare`, `tactician` | `land-warfare-analysis` |
| `surveillance` | `isr`, `reconnaissance`, `collection` | `isr-analysis` |
| `counterintel` | `ci`, `counterintelligence` | `ci-analysis` |
| `logistics` | `supply`, `supply_chain` | `logistics-analysis` |
| `infrastructure` | `critical_infrastructure`, `infra` | `infrastructure-analysis` |
| `defensive` | `defensive_systems`, `air_defense`, `air_defence`, `c_uas` | `defensive-systems` |
| `radar` | `radar_systems` | `radar-analysis` |
| `sonar` | `sonar_systems`, `underwater_acoustics` | `sonar-analysis` |
| `stealth` | `low_observables`, `signature_management` | `low-observables` |
| `rust` | `rust_engineer` | `rust-review` |
| `python` | `python_engineer`, `py` | `python-review` |
| `small_arms` | `smallarms`, `firearms` | `small-arms-analysis` |
| `munitions` | `ordnance`, `ammunition` | `munitions-analysis` |
| `tactics` | `tactical` | `tactics-analysis` |
| `aerospace` | `spacecraft` | `aerospace-engineering` |
| `kill_chain` | `killchain`, `f2t2ea`, `sensor_to_shooter`, `kill_web` | `kill-chain-analysis` |
| `build_chain` | `buildchain` | `build-chain-analysis` |
| `arsenal_os` | `arsenalos`, `factory_software` | `arsenal-os-analysis` |
| `incentives` | `incentive`, `social_engineering`, `social_engineer` | `incentives-analysis` |
| `first_principles` | `firstprinciples`, `first_principles_engineer` | `first-principles-engineering` |
| `blue_team` | `blueteam`, `blue`, `defender`, `host_defense`, `host_integrity`, `soc` | `host-integrity` |

Every specialist is read-only: it cannot edit a file or delegate. It runs on the configured lead
model, and its own tool pack decides what it reads — the packs are in
[docs/SWARM_RUNBOOK.md](SWARM_RUNBOOK.md#3-role-matrix-canonical-names-and-aliases) beside the core
roles. Where `shell` is in the pack, it can run a script over the workspace's data or a scanner
that is already installed, and every command waits for your `y` with the command on screen.

The "On this machine" line is looked up when the prompt is built and nothing is ever run to find
it. Thirty-one specialists get one sentence on whether Python, `uv` and `polars` are on `PATH`;
the Rust expert's is on the Rust tools, the Python expert's on the Python tools, and
`first_principles`' on both; the cyber specialist's is on the six scanners, and the blue-team
analyst's is on the twelve defensive ones — the rootkit and antivirus scanners, the
distribution's integrity checks, and the boot and Secure Boot readers. Four — `osint`, `drone`,
`counterintel` and `incentives` — get
none.

The methods draw lines of their own, stated in each `SKILL.md` under `## Rules`: public sources
only; no exploit code and no scanning a third party; nothing that designs or improves a weapon or
helps target anyone — the missile, loitering-munitions and munitions methods refuse anything past
the depth of a published fact sheet, and the aerospace method refuses anything that designs or
integrates a weapon; the counterintelligence method names no one a suspect on open evidence; the
incentives method profiles no person and drafts no message meant to deceive one; a legal read is
not legal advice, and says at the top when a lawyer is needed; nothing in the books is smoothed;
and the defense-industry method says nothing it states is investment advice. The red-team method
argues and does not execute — no
working exploit, no instructions for attacking a real system, no real person as a target, and a
critique of a defense names the fix — and the host-integrity method reads this machine only,
changes nothing, prints no secret, and ends every answer on the sentence that no run of it calls
a machine clean.

## Loading one

The root model has a `skill` tool. It is a read to the approval gate, so `/permissions allow reads`
covers it.

- `skill` (or `action: "list"`) names what is installed, each with its source and `(loaded)`, then
  any folder that would not read as a skill, with the reason.
- `skill load <name>` returns the whole method in the tool result, and from the next turn on the
  method is in the system prompt. The result also names the files beside the method, if there are
  any.
- A method that names tools this session is not given is refused instead of loaded. The answer
  names the tools, and the specialist the method belongs to, when one carries it, so the work can
  be delegated. Most of the built-in methods are written for a specialist's tools, and a
  specialist is given every tool its own method names.
- `skill read <name> <path>` opens one file from inside the skill's folder, such as
  `scripts/profile.py`: nothing from outside it, no links, and no file that looks like a credential.

```json
{"action": "load", "name": "data-analysis"}
```

In a session that is given every tool the method names:

```text
skill: loaded `data-analysis` (built-in: built in). It is below for the rest of this turn, and in
your instructions from your next turn.

# Skill: data-analysis
Profile a dataset before touching it, then answer with one whole script over CSV, TSV or Parquet…

## Look before you compute
…
```

In a root session, which is not given `xlsx_read`:

```text
skill `data-analysis` names tools this session is not given: xlsx_read. Its method belongs to the
`analyst` role: delegate the work with `delegate_task`.
```

## In a prompt

With skills installed, the system prompt ends with an index:

```text
# Skills
Methods for kinds of work, loaded with `skill` (action: 'load') before a task they fit. A loaded
skill stays in these instructions until refinery closes.
- data-analysis — Profile a dataset, then answer with one whole script over CSV, TSV or Parquet. Load for "analyse this data", "what drive…
- cyber-review (loaded) — Whether a system is vulnerable, and what it exposes. Load for "CVE", "is this vulnerable", "hardening", "800-171", "scan…
…

## Loaded skill: cyber-review
(the whole method)
```

A line is the description cut at 120 characters. The forty-five built-ins come to about 6,400
characters, about 1,600 tokens at the four characters a token the harness counts; a loaded method
is in the prompt only for as long as the run is open.

`/skills` in the TUI shows the same list: the name, its source, ` · loaded`, and a problem line
starting with `!` for a folder that is not a skill.

## In a delegated task

A task can name the skills it should start with, and so can each item of a batch:

```json
{"action": "run", "role": "analyst", "skills": ["data-analysis"], "prompt": "…"}
```

The methods go into the worker's system prompt, each under `# Skill: <name>`. A name that is not
installed fails the launch before anything runs, with the installed ones listed.

## Your own

A folder with a `SKILL.md` in one of two places. A name in the second takes over from the first,
and both take over from a built-in of the same name.

| Source | Folder | `skill list` says |
| :--- | :--- | :--- |
| Built in | compiled into the binary | `built-in` |
| Yours | `~/.config/refinery/skills/<name>/` | `user` |
| The project's | `<workspace>/.refinery/skills/<name>/` | `workspace` |

```text
~/.config/refinery/skills/release-notes/
├── SKILL.md
└── scripts/
    └── changes.py       # `skill read release-notes scripts/changes.py`
```

| | |
|---|---|
| `name` | 1 to 64 characters of `a-z`, `0-9`, `-` and `_`; the folder's name need not match it |
| `description` | required; cut at 1,000 characters |
| The method | everything after the second `---`, at most 32 KiB |
| Installed | 64 at the most; past it the 65th by name and the rest are ignored |
| Files beside the method | 40 are listed, two folders deep, with no dotfiles and no links |

A frontmatter that never closes, a name with a space in it, or a missing description makes the
folder a problem line in `skill list` and `/skills`, not a skill.

## Not here yet

A skill cannot carry scripts a built-in specialist runs for itself: the built-ins are text only. A
loaded skill is kept for the run and not across runs, and nothing learns from a task which skill
the next one like it should start with.
