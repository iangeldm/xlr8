# Spec template

Copy the structure, not the examples. Omit the sections marked as optional when they add nothing. Translate the headings to
the language of the spec; never the metadata.

- One idea per sentence. Exact names: files, functions, tables, routes, texts.
- Describe the solution. Include code only for contracts and data structures.
- A small spec fits on one page. Do not fill sections to make it look complete.

````markdown
---
id: 39
title: "Assign advisors by segment"
status: pending
type: feature
size: medium
currentVersion: 1.2.0
targetVersion: 1.3.0
dependsOn: []
newDependencies: []
branch: null
createdAt: 2026-01-31
approvedAt: null
implementedAt: null
---

# Spec 39: Assign advisors by segment

> One sentence that explains what will exist when this is finished.

## Why

The problem and who has it.

## Scope

**In**

- Concrete behavior.

**Out**

- What was mentioned or could be expected, and is not included. With the reason if it is not obvious.

## Project context

Files and patterns to follow, what is reused, and which conventions apply. With paths.

## Technical solution

How it will work, from the entry to the result. Technologies and libraries, with their version and the reason for each new
one.

## Data

Optional. Real structures, names and types, indexes, and what happens to the existing data.

## Implementation plan

Each step leaves the application working and is one commit.

- [ ] **Step 1: Add the segment to conversations**
  - Files: `prisma/schema.prisma`, `prisma/migrations/` (new)
  - Do: what changes, with enough detail not to have to decide anything.
  - Check: `pnpm test segments`
  - Covers: AC-1
  - Commit: `feat(conversations): add the customer segment`

## Acceptance criteria

Each one is answered with yes or no.

- [ ] **AC-1** (test): Given a new chat, when the customer chooses "Sales", then the chat has the segment `sales`.
- [ ] **AC-2** (command): `pnpm build` finishes without errors.
- [ ] **AC-3** (manual): On a 375 px screen, the list has no horizontal scroll.

<!-- Not valid: "Assignment works well", "Errors are handled", "It is fast". Write what is done and what is seen:
"With 200 advisors, assigning a chat takes less than 100 ms in `pnpm bench`". Do not copy this comment. -->

## Edge cases and errors

| Case | Expected result |
| --- | --- |
| Two chats arrive at the same time | Each one gets a single advisor |

## Security and privacy

Optional. Who can do what, where it is checked, and which data is exposed.

## Decisions

- **Chosen:** what and why.
- **Rejected:** what and why.

## Risks

Optional.

| Risk | Mitigation |
| --- | --- |

## Commit rules

- One commit per step, only when its checks pass. The next step does not start before that.
- Conventional Commits, or the style of the repository.
- Clean messages about the change. No co-authors, no "Generated with" and no names of AI tools or models, in commits,
  branches or pull requests.

## History

- 2026-01-31: created.
````

## Values

| Field | Values |
| --- | --- |
| `status` | `pending`, `approved`, `in-progress`, `implemented`, `obsolete` |
| `type` | `feature`, `fix`, `refactor`, `performance`, `security`, `docs`, `chore` |
| `size` | `small`, `medium`, `large` |
| `dependsOn` | Numbers of specs that must be implemented first |
| `newDependencies` | Agreed libraries with their version, such as `["date-fns@4.1.0"]` |
| `branch` | Filled in by `/spec-impl` when it creates one |
