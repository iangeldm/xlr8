---
name: spec-list
description: Lists the specs of the project with their status, progress and next step.
argument-hint: "[status or text]"
disable-model-invocation: true
allowed-tools: Read, Glob, Grep, AskUserQuestion, Bash(git status:*), Bash(git log:*), Bash(git diff:*), Bash(git show:*), Bash(git branch:*), Bash(ls:*), Bash(cat:*), Bash(date:*), Bash(echo:*), Bash(grep:*)
---

# /spec-list

Show where the work is. Reply in the language the developer uses. Change nothing.

## Any agent

- Follow this skill only if the developer asked for it by name, such as `/spec-list` or `$spec-list`.
  If you loaded it on your own, stop and suggest it instead.
- Some agents do not fill in the data below. If you see a placeholder instead of the arguments, use what the developer wrote
  with the command. If you see a command instead of its result, run it, or its equivalent in your shell, before continuing.
- If you do not have a tool named here, use your equivalent. Without `AskUserQuestion` or a similar one, or if it
  fails, write the questions as a numbered list with lettered options and end your turn. Never answer them yourself.
- Commands are written `/name`. If your agent uses another form, such as `$name` in Codex, write them that way.

## Data

Filter: $ARGUMENTS

Metadata:
!`grep -HE -m 12 "^(title|status|targetVersion|dependsOn|branch):|^> [*][*](Estado|Status):" specs/*.md 2>/dev/null || echo "There are no specs"`

Finished steps:
!`grep -cE "^- \[[xX]\] [*][*][^*]+ [0-9]+:" specs/*.md 2>/dev/null || echo "None"`

Unfinished steps:
!`grep -cE "^- \[ \] [*][*][^*]+ [0-9]+:" specs/*.md 2>/dev/null || echo "None"`

## Reply

- A table with the specs that are not implemented or obsolete: number, title, status, steps done and next command.
  `in-progress` first, then `approved`, then `pending`.
- For the others, only the count, unless the filter asks for them. The filter may be a status, a number or any text.
- Older headers count by meaning: Borrador = `pending`, Aprobado = `approved`, En verificación = `in-progress`.
- Specs written with another structure have no steps to count: leave that cell empty.
- Warn about two specs with the same number, more than one in progress, or one that depends on another not implemented.
- If there are no specs, suggest `/spec <what you want to build>`.

| Status | Next command |
| --- | --- |
| `pending` | `/spec-approved @<path>` |
| `approved` | `/spec-impl @<path>` |
| `in-progress` | `/spec-impl @<path>`, or `/spec-check @<path>` if every step is done |
