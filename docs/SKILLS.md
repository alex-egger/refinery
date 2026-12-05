# Skills

A skill is a method the model loads when a task calls for one: a folder with a `SKILL.md` that holds
two frontmatter lines and a way of working. It is not a prompt that is always on. The instructions
carry an index of what is installed, one line per skill, and a whole method goes in only when it is
loaded. A specialist starts with its own.

Eleven come compiled in. This is the cyber review's, shortened:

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

Each one ends the same way: one claim per line with its source next to it, what is confirmed kept
apart from what is inferred, and what could not be checked said out loud.

## A specialist starts with one

Eleven of the roles `delegate_task` takes are read-only specialists, and each has a method compiled
into its preamble. The cyber specialist's instructions read:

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

| Role | Aliases | Its method | For |
| :--- | :--- | :--- | :--- |
| `analyst` | `data_analyst`, `data-analyst`, `analytics` | `data-analysis` | the data in a workspace |
| `quant` | `quant_analyst`, `quant-analyst`, `financial_analyst`, `financial-analyst`, `finance` | `quant-research` | prices, returns, volatility, backtests |
| `osint` | `osint_specialist`, `osint-specialist` | `osint-method` | a name, a host, an organisation |
| `defense` | `defense_specialist`, `defense-specialist`, `defence`, `military` | `defense-analysis` | a program, a budget, a doctrine |
| `cyber` | `cyber_specialist`, `cyber-specialist`, `security` | `cyber-review` | a system's security |
| `drone` | `drone_warfare`, `drone-warfare`, `uas` | `drone-analysis` | uncrewed systems and their use |
| `manufacturing` | `manufacturing_specialist`, `manufacturing-specialist`, `industrial`, `production` | `production-analysis` | a line's production data |
| `hardware` | `hardware_engineer`, `electrical`, `electrical_engineer`, `ee`, `product_design`, `practical_engineering` | `hardware-design` | a product, its parts and its electronics |
| `geopolitics` | `geopolitical`, `geopolitical_analyst`, `international_relations`, `foreign_policy` | `geopolitical-analysis` | a region, an actor, a conflict |
| `legal` | `law`, `lawyer`, `attorney`, `legal_analyst` | `legal-analysis` | a contract, a statute, a dispute |
| `cfo` | `accounting`, `accountant`, `cfo_strategist`, `controller`, `corporate_finance` | `cfo-strategy` | the statements, the runway, the covenants |

The "On this machine" line is looked up when the prompt is built and nothing is ever run to find
it. Eight of them get one sentence on whether Python, `uv` and `polars` are on `PATH`; the cyber
specialist gets one on the six scanners, and `osint` and `drone` get neither. The tools each role
is given are in the [role matrix](SWARM_RUNBOOK.md#3-role-matrix-canonical-names-and-aliases).

A specialist cannot edit a file or delegate. Its `shell` can run a script over the workspace's
data, or a scanner that is already installed, and every command waits for your `y` with the command
on screen. The methods draw lines of their own: no exploit code and no scanning a third party;
nothing that designs or improves a weapon or helps target anyone; a legal read is not legal advice,
and says at the top when a lawyer is needed; nothing in the books is smoothed.

## Loading one

The root model has a `skill` tool. It is a read to the approval gate, so `/permissions allow reads`
covers it.

- `skill` (or `action: "list"`) names what is installed, each with its source and `(loaded)`, then
  any folder that would not read as a skill, with the reason.
- `skill load <name>` returns the whole method in the tool result, and from the next turn on the
  method is in the system prompt. The result also names the files beside the method, if there are
  any.
- `skill read <name> <path>` opens one file from inside the skill's folder, such as
  `scripts/profile.py`: nothing from outside it, no links, and no file that looks like a credential.

```json
{"action": "load", "name": "data-analysis"}
```

```text
skill: loaded `data-analysis` (built-in: built in). It is below for the rest of this turn, and in
your instructions from your next turn.

# Skill: data-analysis
Profile a dataset before touching it, then answer with one whole script over CSV, TSV or Parquet…

## Look before you compute
…
```

## In a prompt

With skills installed, the system prompt ends with an index:

```text
# Skills
Methods for kinds of work, loaded with `skill` (action: 'load') before a task they fit. A loaded
skill stays in these instructions until refinery closes.
- data-analysis — Profile a dataset before touching it, then answer with one whole script over CSV, TSV or Parquet using pandas or pol…
- cyber-review (loaded) — Whether a system is vulnerable, and what it exposes. Load for "CVE", "is this vulnerable", "harde…
…

## Loaded skill: cyber-review
(the whole method)
```

A line is the description cut at 120 characters. The eleven built-ins come to 1,728 characters,
about 430 tokens at the four characters a token the harness counts; a loaded method is in the
prompt only for as long as the run is open.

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
