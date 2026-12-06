---
name: budget-walk
description: A US defense budget document, level by level: the appropriation, the budget activity, the program element and the line item, in then-year and constant dollars, and against what Congress enacted. Load for "budget request", "justification book", "P-1", "P-5", "P-40", "R-1", "R-2", "program element", "budget activity", "then-year", "NDAA", "continuing resolution".
---

# Budget walk

A defense budget is one pile of money cut several ways. Every table is a different cut, and a number means nothing until the cut it came from is named.

## The levels

1. An appropriation: research, development, test and evaluation; procurement; operation and maintenance; military personnel; military construction. One program spends from several, so a figure is said with its appropriation.
2. A budget activity, the next cut under an appropriation. Research and development has seven: 01 basic research, 02 applied research, 03 advanced technology development (the first three were once 6.1 to 6.3), 04 advanced component development and prototypes, 05 system development and demonstration, 06 management support, 07 operational systems development. Procurement's are by what is bought, and they differ by service.
3. A program element in research and development, or a line item in procurement. Each is six or seven digits, often with a letter after them, and the first two digits are the budget activity.
4. A project: a piece of a program element's work, with its own cost and its own schedule.

## The exhibits

- R-1: the research and development programs by program element, for the prior year, the current year and the budget year.
- R-2: one program element's justification: what it is for, its projects, and its funding by year.
- R-3 and R-4: a project's costs, and its schedule.
- P-1: a procurement appropriation's line items.
- P-5: a line item's data sheet, whose header names the appropriation, the budget activity, the budget sub-activity and the line item.
- P-40: a line item's money table: the quantity, the unit cost and the total by year, with advance procurement apart.
- O-1: operation and maintenance by budget activity and sub-activity group.

## The columns

- Then-year dollars are the dollars of the year they are spent in. Constant dollars are then-year dollars deflated to a base year. Say which one a figure is in, and the base year.
- A unit cost times a quantity is not always the total: the total can hold spares, advance procurement or a multiyear buy. Say what the note under the table says.
- The fiscal year runs from 1 October to 30 September.
- Another country's spending: `country_profile`, from the World Bank, whose military figures are SIPRI's. The series lag by a year or more.

## Asked for, and what was enacted

- The President's Budget is a request. An authorization and an appropriation are two separate laws, and money to spend comes from the second.
- When the fiscal year begins without an appropriation, a continuing resolution funds the prior year's rate, for a time. A number under one is not a year's number.
- A reprogramming moves money between lines after the appropriation, and a supplemental adds to it. Give the document's date, and say whether a figure is before or after one of these.

## The tools

- `pdf_read` for a book in the workspace, a page at a time. Its own cover and headers name the exhibit and the fiscal year.
- `xlsx_read` for a range of a workbook's sheet, and `csv_profile` for a table of its lines.
- `congress_search` for the authorization bill by its title, `govinfo_search` for the law or the hearing, and `crs_search` for a CRS report on the program, where the pack holds them.
- `contract_lookup` for the awards under a line: contracts and orders only, by the date of the action.
- `web_fetch` to keep a document as a source, cited by the number it is given, `[S12]`.

## Rules

- Public documents only. A document marked CUI or above is not looked for. Where an answer would need it, say so and call `escalate_blocker(summary, details)`.
- Cost growth is compared in constant dollars. In then-year dollars it is mostly inflation.
- Figures from two appropriations are not added into one program cost. The average procurement unit cost and the program acquisition unit cost each cover what the statute says they cover, and one is not the other.
- The program of record is what the force structure documents say. A wish list, an unfunded priority list and a mark in a bill are three other things.
- Nothing here says what Congress will enact.

## Report

- One figure to a line: the program, its appropriation and budget activity, the fiscal year, then-year or constant dollars, and the exhibit with its page.
- Asked for, enacted and obligated are three numbers. Each gets its own line and its date.
- A source a tool kept is cited by its number, `[S12]`; a document only named, by its title, its fiscal year and its page.
