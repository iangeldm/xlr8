---
name: spec-impl
description: Implements an approved spec directly on main. Validates that the state means "Approved" (in any language), then implements step by step with pauses to review diffs, and closes the spec with a versioned release (version bump, CHANGELOG, docs).
disable-model-invocation: true
argument-hint: <NN-spec-name>
allowed-tools: Read, Glob, Grep, Edit, Write, AskUserQuestion, Bash(git status:*), Bash(git branch:*), Bash(git log:*), Bash(git diff:*), Bash(git add:*), Bash(git commit:*), Bash(git show:*), Bash(cat:*), Bash(ls:*)
---

# /spec-impl — Implementer of approved specs

## Session context

Current repository state:
!`git status --short`

Current branch:
!`git branch --show-current`

Specs available in this folder:
!`ls specs/ 2>/dev/null || echo "The specs/ folder does not exist"`

Workflow config:
!`cat specs/.spec-config.yml 2>/dev/null || echo "No config file — defaults apply: AutoCommitSteps: false"`

---

## Instructions

Follow these four phases in strict order. **Do not advance to the next phase if the previous one did not complete correctly.**

---

### Phase 1 — Identify the spec

The received argument is: `$ARGUMENTS`

If `$ARGUMENTS` is empty:

- List the files available in `specs/` (you already have them above).
- Ask the user to specify the exact name of the spec.
- Stop and wait for an answer. Do not continue.

If `$ARGUMENTS` has a value:

- Look for the file in `specs/`. The user may have written the full name (`01-mvp-arkanoid`), only the number (`01`), or only the slug (`mvp-arkanoid`). Try to find the correct file in any of those cases.
- If you do not find the file, show the available specs and ask the user to correct the name.
- If you do find it, continue to Phase 2.

---

### Phase 2 — Validate the spec's state

Read the spec file you located in Phase 1 using the Read tool or `cat`.

In the file's contents, look for the line that contains the spec's state. The header label is typically `**Status:**` (English) or `**Estado:**` (Spanish), but it may use any language. Match by position (status line near the top of the spec) and by the surrounding state machine, not by the exact label.

**Absolute rule:** You can only continue if the state **means "Approved"** — regardless of the language used.

Treat any of the following (and their equivalents in other languages) as the **Approved** state and continue:

- English: `Approved`
- Spanish: `Aprobado`
- Portuguese: `Aprovado`
- French: `Approuvé`
- German: `Genehmigt`
- Italian: `Approvato`
- …or any other language's word that clearly means "approved"

Anything else (Draft / Borrador, In review / En revisión, Implemented / Implementado, Obsolete / Obsoleto, or any unrecognized value) means **stop** and show the error message below.

| State category                            | Examples (any language)                           | Action                                                                     |
| ----------------------------------------- | ------------------------------------------------- | -------------------------------------------------------------------------- |
| Approved                                  | `Approved`, `Aprobado`, `Aprovado`, `Approuvé`, … | Continue to Phase 3.                                                       |
| Draft                                     | `Draft`, `Borrador`, …                            | Stop. Show the error message below.                                        |
| In review                                 | `In review`, `En revisión`, …                     | Stop. Show the error message below.                                        |
| Implemented                               | `Implemented`, `Implementado`, …                  | Stop. Show the error message below.                                        |
| Obsolete                                  | `Obsolete`, `Obsoleto`, …                         | Stop. Show the error message below.                                        |
| State line not found / unrecognized value | —                                                 | Stop. The file does not follow the expected format. Tell this to the user. |

If you are unsure whether a value means "approved", **do not assume**. Stop and ask the user to clarify or to update the spec to the canonical wording.

**Standard error message when the state does not mean Approved:**

```
❌ I cannot implement this spec.

Current state: [STATE FOUND]
I only work with specs whose state means "Approved" (e.g. `Approved`, `Aprobado`,
or the equivalent in another language).

To continue you have two options:
  1. If the spec is ready to be implemented, open it and change the state
     to "Approved" (or the equivalent term your team uses) manually.
     That change is made by the human, not the agent.
  2. If the spec still needs work, use /spec [name] to resume it.
```

Do not offer alternatives, do not suggest "I can still start if you want". The block is intentional.

---

### Phase 3 — Check the working tree (work happens on `main`)

This project has no feature branches and no pull requests: **every spec is implemented directly on `main`**. Never create, switch or delete branches.

Once you have confirmed the state means `Approved`:

0. **Check the current branch.** If the branch shown in the session context is not `main`, stop and tell the user: "You are on `<branch>`, but specs are implemented on `main`. Switch to `main` and re-run this command." Do not switch for them.

1. **Check the working tree.** Look at the `git status --short` output in the session context above. If it is **not empty**, stop and show the pending changes, then ask:

   ```
   ⚠️ There are uncommitted changes in the working tree.
   They would get mixed with this spec's changes. What do you want to do?
     1. Commit or stash them yourself, then re-run this command  (recommended)
     2. Continue anyway — the changes stay in the working tree
   ```

   Wait for the answer. **Do not stash or commit on the user's behalf** unless they explicitly ask for it. If the working tree is clean, skip straight to step 2 without mentioning it.

2. **Resuming previous work.** If `git log --oneline` shows commits for this spec (e.g. `spec-NN-step-MM` or `feat:` commits that match the plan), tell the user which steps of the plan already look done and which step you propose to resume from. Wait for confirmation on the resume point before implementing anything.

3. Visually confirm to the user the spec is ready:

   ```
   ✅ Ready to implement.

   Spec:    specs/NN-slug.md
   Branch:  main
   State:   Approved   (← echo back the actual value found in the spec)
   Version: vX.Y.Z → vX.Y'.Z'   (← current Cargo.toml version → target version from docs/SPEC-PLAN.md or the spec)
   ```

4. **Do not start implementing yet.** First show the spec summary to the user so they have it fresh. Extract and show:
   - The **objective** (the line after `**Objective:**` / `**Objetivo:**` / equivalent label).
   - The **scope** (the `## Scope` / `## Alcance` / equivalent section).
   - The **implementation plan** (the section with the numbered steps — `## Implementation plan` / `## Plan de implementación` / equivalent).
   - The **acceptance criteria** (the checklist — `## Acceptance criteria` / `## Criterios de aceptación` / equivalent).

Match section headings by meaning, not by exact wording — the spec may be authored in any language.

---

### Phase 4 — Implement step by step

After showing the spec summary, tell the user:

```
I am going to implement the spec following the implementation plan exactly.
I will pause after each step so you can review the diff.
Each step will be committed as spec-NN-step-MM.   (← only if AutoCommitSteps is true)

Shall we start with Step 1?
```

Wait for explicit confirmation ("yes", "go ahead", "go", or equivalent). Do not start without it.

Once confirmed, follow these rules during the entire implementation:

**Committing is controlled by the `AutoCommitSteps` flag** in the **Workflow config** shown in the session context above. If the config file does not exist, the value is missing, or the value is unrecognized → treat it as `false` (the default). Only an explicit `true` (in any capitalization) enables per-step commits.

- **`AutoCommitSteps: false` (default) — never commit automatically.** Not per step, not at the end. You write the code and show the diff; committing is the user's decision and the user's command. Only commit if they explicitly ask you to.
- **`AutoCommitSteps: true` — commit each step as soon as it is finished**, before pausing for review:
  - Stage only the files you created, modified or deleted in this step: `git add -- <file> <file> …`. Never use `git add -A` or `git add .` — they could sweep in changes that do not belong to the step.
  - Commit with the message `spec-NN-step-MM` and nothing else (no description, no body). `NN` is the spec number and `MM` is the step number from the implementation plan, both zero-padded to two digits. Example: step 3 of `01-mvp-arkanoid.md` → `spec-01-step-03`.
  - If the user asks for adjustments to the step while reviewing it, apply them and fold them into the same commit (`git add -- <files>` + `git commit --amend --no-edit`), so each step stays a single commit. Only ever amend the commit of the step currently under review, never an earlier one.
  - If the commit fails (e.g. a pre-commit hook rejects it), stop and show the error. Never bypass hooks with `--no-verify`.
  - Never push.

**One rule above all:** implement what the spec says. If something in the spec looks suboptimal to you, mention it as an observation but implement what was agreed. Changes to the spec go into the spec, not into the code by surprise.

**Work rhythm:**

- Implement one step of the plan.
- If `AutoCommitSteps` is `true`, commit the step as described above.
- Show a summary of which files you touched and what you did. If you committed, add the commit line: `Committed as spec-NN-step-MM (<short hash>)` — the user can review it with `git show HEAD`.
- Say: `Step N completed. Could you review the diff and let me know if I continue with Step N+1?`
- Wait for confirmation before continuing.

**If during the implementation you find an ambiguity** the spec does not resolve:

- Stop.
- Describe the ambiguity exactly.
- Present two or three concrete options.
- Wait for the user's decision.
- Do not improvise.

**If the user asks for something that is out of the spec's scope:**

- Remind them that it is out of this spec's scope.
- Suggest noting it down for the next spec.
- Do not implement it as part of this spec.

**When finishing the last step:** close the spec as a release. Do all of this before reporting, without committing (unless `AutoCommitSteps` is `true`):

1. Verify every acceptance criterion you can check yourself (`cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo build --release`, plus anything you can observe without injecting input into the user's desktop). List the criteria that need a manual check by the user.
2. **Version bump (SemVer):** set the target version in `Cargo.toml` (and let `Cargo.lock` update via `cargo build`). The target version comes from `docs/SPEC-PLAN.md` or the spec header; if neither says, ask.
3. **CHANGELOG.md:** move the spec's entries from `[Unreleased]` into a new `## [X.Y.Z] - YYYY-MM-DD` section (Keep a Changelog groups: Added / Changed / Fixed / Removed / Performance), and update the compare links at the bottom.
4. **Docs:** update `README.md` (status line and feature list), `docs/ROADMAP.md` (spec state + version) and any user-facing docs the spec touched (config/theme format, shortcuts).
5. **Spec:** set its state to `Implemented` (or the repo's equivalent) and tick the acceptance criteria that passed. Record approved deviations in the spec.
6. Report:

```
✅ All steps of the plan are implemented and the release is prepared.

Version: vX.Y.Z (Cargo.toml, CHANGELOG, README, ROADMAP updated)
Manual checks pending: <list or "none">

Next: commit, tag vX.Y.Z and push from your side.
```

---

## Summary of expected behavior

```
/spec-impl 01-mvp-arkanoid

  Phase 1  →  Finds specs/01-mvp-arkanoid.md
  Phase 2  →  Reads the state → "Approved" (or "Aprobado", etc.) → ✅ continues
  Phase 3  →  Confirms branch is main and the tree is clean
              Shows objective, scope, plan, criteria and target version
  Phase 4  →  Implements step by step with pauses
              Closes the spec: verifies criteria, bumps version, CHANGELOG, docs

/spec-impl 02-powerups  (state: Draft / Borrador)

  Phase 1  →  Finds specs/02-powerups.md
  Phase 2  →  Reads the state → "Draft" → ❌ stops
              Shows the standard error message
              Does not touch code
```

**There are no feature branches:** every spec is implemented on `main`.

**Per-step commits are controlled by the `AutoCommitSteps` flag** in `specs/.spec-config.yml`. It defaults to `false` (never commit). Set it to `true` to make Phase 4 commit each finished step as `spec-NN-step-MM`.
