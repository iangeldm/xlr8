---
name: spec-change
description: Changes or extends a spec. Analyzes the impact, asks what is needed, updates the plan and the criteria, and returns it to pending.
argument-hint: "@specs/NN-slug.md <what to change>"
disable-model-invocation: true
allowed-tools: Read, Glob, Grep, Edit, Write, AskUserQuestion, Bash(git status:*), Bash(git log:*), Bash(git diff:*), Bash(git show:*), Bash(git branch:*), Bash(ls:*), Bash(cat:*), Bash(date:*), Bash(echo:*), WebSearch, WebFetch
---

# /spec-change

Change the spec, not the code. Reply in the language the developer uses. 

## Any agent

- Follow this skill only if the developer asked for it by name, such as `/spec-change` or `$spec-change`.
  If you loaded it on your own, stop and suggest it instead.
- Some agents do not fill in the data below. If you see a placeholder instead of the arguments, use what the developer wrote
  with the command. If you see a command instead of its result, run it, or its equivalent in your shell, before continuing.
- If you do not have a tool named here, use your equivalent. Without `AskUserQuestion` or a similar one, or if it
  fails, write the questions as a numbered list with lettered options and end your turn. Never answer them yourself.
- Commands are written `/name`. If your agent uses another form, such as `$name` in Codex, write them that way.

## Data

Arguments: $ARGUMENTS

Today:
!`date +%F`

Existing specs:
!`ls specs/ 2>/dev/null || echo "The specs/ folder does not exist yet"`

Pending changes:
!`git status --short 2>/dev/null || echo "NOT A GIT REPOSITORY"`

Current branch:
!`git branch --show-current 2>/dev/null || echo "none"`

## Find the spec

The first word of the arguments says which spec: a path (`specs/39-x.md`, with or without `@`), a number (`39`) or a
slug. If it is missing, use the only spec that fits this command; if several fit, show them and ask. If it does not
exist, show the closest ones and stop.

The metadata is in the YAML front matter. Older specs have a header such as `> **Estado:** Aprobado` instead: read it by
meaning, in any language (Borrador/Draft = `pending`, Aprobado = `approved`, En verificación = `in-progress`,
Implementado = `implemented`, Obsoleto = `obsolete`). When you update one of those, change the value in its own format and
language. Do not convert the file.

## Steps

1. Read the spec and the code it affects. If the change was not described, ask for it.
2. Check the status:
   - `implemented`: do not rewrite what was already delivered. For a correction, recommend `/spec-fix`; for something new,
     `/spec` with a spec that depends on this one. Stop.
   - `obsolete`: propose a new spec. Stop.
   - `in-progress` with uncommitted code: say it first. It must be committed or finished before `/spec-impl` can continue.
3. Analyze the impact: scope, data, steps, criteria, version, risks and other specs. Say if the change contradicts a previous
   decision, or if it is large enough to be another spec.
4. Ask what the change leaves open with `AskUserQuestion`: concrete options, the recommended one first. If the tool is not
   available, write a numbered list and wait. Do not ask what is already decided.
5. Update every affected section so that the spec reads as one document, without leftovers of the previous version.
   - A finished step stays ticked and is not edited. If its result must change, add a new step.
   - Update `targetVersion` if the kind of change is different.
   - Move the replaced decision to the rejected ones, with the reason.
   - Add a line to the history: date, what changed and why.
6. Set `status: pending` and `approvedAt: null`. The previous approval was for another text.
7. Read it again: every criterion has a step, and nothing is contradictory.
8. Reply with what changed, its impact and the next command: `/spec-approved @<path>`. Do not commit or implement.
