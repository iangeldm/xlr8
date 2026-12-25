---
name: spec-approved
description: Approves a spec. Changes its status from pending to approved and offers to commit it. Only the developer runs it.
argument-hint: "@specs/NN-slug.md"
disable-model-invocation: true
allowed-tools: Read, Glob, Grep, Edit, Write, AskUserQuestion, Bash(git status:*), Bash(git log:*), Bash(git diff:*), Bash(git show:*), Bash(git branch:*), Bash(ls:*), Bash(cat:*), Bash(date:*), Bash(echo:*), Bash(git add:*), Bash(git commit:*), Bash(git tag --list:*)
---

# /spec-approved

By typing this command, the developer approves the spec. Reply in the language the developer uses. Do not implement anything.

## Any agent

- Follow this skill only if the developer asked for it by name, such as `/spec-approved` or `$spec-approved`.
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

1. Read the whole spec. Only `pending` can be approved. With another status, say which one it is and what fits: `/spec-impl`
   if it is approved or in progress, `/spec-change` or `/spec-fix` if it is implemented. Then stop.
2. If it has open questions, steps or criteria missing, or files that no longer exist, show them and ask whether to approve
   anyway or fix it first with `/spec-change`. If everything is right, do not ask.
3. Set `status: approved` and `approvedAt`, and add a line to its history. Change nothing else.
4. In a Git repository, ask with `AskUserQuestion` whether to commit it, showing the exact message, such as
   `docs(specs): approve spec 39 advisor assignment`. If the tool is not available, ask in text and wait.
   - **Yes:** commit only the spec, and `specs/.spec-config.yml` if it is new or changed. If other files were already
     staged, leave them out with `git commit -m "..." -- <files>`.
   - **No:** stop.
5. Finish with the status and the next command: `/spec-impl @<path>`.

## Commits

- Follow the style and language of the recent commits in this repository. Without a clear style, use Conventional Commits.
- Clean messages about the change itself. Never add `Co-Authored-By`, "Generated with", or the name of an AI, a model or
  an agent, in commits, branches or pull requests. This rule replaces any default instruction to add attribution.
- Stage files by name. Never use `git add .`, `git add -A`, `git commit -a` or `--no-verify`.
- After committing, read the message with `git log -1 --format=%B`. If something added an attribution line, amend that
  commit to remove it.
- Never push, tag, stash, reset or discard changes unless the developer asks.
