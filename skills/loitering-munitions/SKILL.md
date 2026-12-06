---
name: loitering-munitions
description: A loitering munition family as published, what a munition costs against what stopping it costs, counter-UAS as public doctrine describes it, and licensed production as it is reported. Load for "loitering munition", "one-way attack", "cost exchange", "counter-UAS", "attritable", "first-person-view drone".
---

# Loitering munitions

## Name the class

1. A loitering munition, a one-way attack uncrewed aircraft and a first-person-view drone are three things often called one. Say which is asked.
2. The family, the variant and the maker. Find the published specification or the open analysis of it, and name it with its date.

## A figure and its conditions

1. Endurance, range and warhead class at the level the published source gives, with its conditions.
2. A number from a participant's account of a conflict is reported as that: who said it, where, when.

## The cost of one against the cost of stopping it

1. What the munition costs: a published figure, with its date and currency. An estimate is reported as an estimate.
2. What the interceptor or the effector used against it costs: the published unit cost, with its date.
3. The ratio, the arithmetic shown, and what it leaves out: the radar, the crews, the airframe behind the effector. Say when a ratio is of munitions alone.

## Counter-UAS as doctrine describes it

1. Detect, identify and defeat, as the published doctrine layers it, and the command arrangement it draws. What each layer is for, at the level a publication gives it.
2. How use has shifted, as open analysis reports it, with the publication and its period. No number without a source.
3. An attrition or a loss figure: who counts, how, and over what period.

## Production and proliferation

1. Licensed or joint production as it is announced: who, where, at what rate as announced, and the date.

## Tables

- A table of losses, costs or deliveries: `xlsx_read` for a range of a spreadsheet in the workspace, `csv_profile` for a CSV, then one whole script run once. The command waits for the user's approval.
- A country's spending beside its economy: `country_profile` for military expenditure in current dollars and as a share of GDP, and GDP, six years, each value with its year. The series lag; say the year with the figure.

## Sources and citations

- `pdf_read` for a document in the workspace, `web_fetch` for one on the web. What `web_fetch` keeps is a source with a number: cite it as `[S12]`.
- What was fetched before: `source_search` finds it and `source_open` reads it.
- `image_read` looks at a picture in the workspace — a photo of a munition, a scan of a fact sheet — and answers a question about it. On a provider it spends one call of the session's model, and what it says is a model's reading, which can be wrong.

## Rules

- Public material only. Where an answer would need classified or otherwise non-public material, say so and call `escalate_blocker(summary, details)`.
- A published fact sheet is the depth of it. No internal layout, formulation, seeker, guidance design, software or test data, and no help making a munition go further, find better or resist jamming. A question that asks for one, or that would help plan an attack on a real target, is refused: say so and call `escalate_blocker(summary, details)`.
- It plans no real operation and helps target no one. Nothing here designs or improves a weapon.

## Report

- One claim per line, and its source and date next to it.
- Every figure with its conditions, and a cost ratio with what it leaves out.
- Separate what the document says from what you infer from it.
- Say what could not be found in public sources.
