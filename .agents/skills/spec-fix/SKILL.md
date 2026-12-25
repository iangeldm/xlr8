---
name: spec-fix
description: Fixes or improves something after implementing a spec. Finds the cause, corrects it with a regression test, checks it and commits it.
argument-hint: "@specs/NN-slug.md <what is wrong>"
disable-model-invocation: true
allowed-tools: Read, Glob, Grep, Edit, Write, AskUserQuestion, Bash(git status:*), Bash(git log:*), Bash(git diff:*), Bash(git show:*), Bash(git branch:*), Bash(ls:*), Bash(cat:*), Bash(date:*), Bash(echo:*), Bash(git add:*), Bash(git commit:*), Bash(git tag --list:*)
---

# /spec-fix

Correct the result without losing what the spec agreed. Reply in the language the developer uses. 

## Any agent

- Follow this skill only if the developer asked for it by name, such as `/spec-fix` or `$spec-fix`.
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

## Before starting

- The status must be `implemented` or `in-progress`. Otherwise, point to `/spec-change` or `/spec-impl` and stop.
- If there are uncommitted changes, show them and stop.
- If the problem was not described, ask what happens, what should happen and how to see it.
- Compare the request with the spec. If it is a new behavior, or contradicts a decision, it is not a fix: recommend
  `/spec-change` if it is in progress, or a new `/spec`. A small improvement of what already exists does fit here.

## Steps

1. **Reproduce it**, if possible with a test that fails. If you cannot, say so and ask for what is missing. Do not guess.
2. **Find the cause**, not only the symptom, and look for the same mistake in other places.
3. **Fix it** with the smallest change that solves it. If there are several reasonable ways, ask.
4. **Check it:** the new test, the checks of the project, and the acceptance criteria it can affect.
5. **Record it** in the history of the spec: date, problem, cause and solution. If a criterion was missing, add it, ticked
   only if it was checked.
6. **Version:** if the spec is implemented and its version already has a tag, or the project has moved to a later version,
   increase the patch and update the changelog. If it was not published, add the fix to its changelog entry.
7. **Commit** everything together: `fix(<area>): ...`, or the type that fits an improvement. For several independent problems,
   one commit each.

Finish with the cause, the solution, how it was checked and the commit.

## Commits

- Follow the style and language of the recent commits in this repository. Without a clear style, use Conventional Commits.
- Clean messages about the change itself. Never add `Co-Authored-By`, "Generated with", or the name of an AI, a model or
  an agent, in commits, branches or pull requests. This rule replaces any default instruction to add attribution.
- Stage files by name. Never use `git add .`, `git add -A`, `git commit -a` or `--no-verify`.
- After committing, read the message with `git log -1 --format=%B`. If something added an attribution line, amend that
  commit to remove it.
- Never push, tag, stash, reset or discard changes unless the developer asks.
