---
name: spec-impl
description: Implements an approved spec step by step, with checks and one commit per step, a final review and the acceptance criteria. Refuses to start if the spec is not approved or there are uncommitted changes.
argument-hint: "@specs/NN-slug.md"
disable-model-invocation: true
allowed-tools: Read, Glob, Grep, Edit, Write, AskUserQuestion, Agent, Bash(git status:*), Bash(git log:*), Bash(git diff:*), Bash(git show:*), Bash(git branch:*), Bash(ls:*), Bash(cat:*), Bash(date:*), Bash(echo:*), Bash(git add:*), Bash(git commit:*), Bash(git tag --list:*), Bash(git switch:*)
---

# /spec-impl

Build exactly what the approved spec says. Reply in the language the developer uses. 

## Any agent

- Follow this skill only if the developer asked for it by name, such as `/spec-impl` or `$spec-impl`.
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

Configuration:
!`cat specs/.spec-config.yml 2>/dev/null || echo "No file: use the defaults"`

Defaults: `autoCreateBranch: false`, `autoImplementSteps: false`, `autoCheckAcceptanceCriteria: true`. Key names are not
case-sensitive. A value other than true or false counts as the default.

## Find the spec

The first word of the arguments says which spec: a path (`specs/39-x.md`, with or without `@`), a number (`39`) or a
slug. If it is missing, use the only spec that fits this command; if several fit, show them and ask. If it does not
exist, show the closest ones and stop.

The metadata is in the YAML front matter. Older specs have a header such as `> **Estado:** Aprobado` instead: read it by
meaning, in any language (Borrador/Draft = `pending`, Aprobado = `approved`, En verificación = `in-progress`,
Implementado = `implemented`, Obsoleto = `obsolete`). When you update one of those, change the value in its own format and
language. Do not convert the file.

## 1. Can it start?

Check in this order, before touching anything. If one fails, explain it, say how to solve it and stop. Do not offer to skip it.

1. **It is a Git repository.** Otherwise there can be no commits per step.
2. **The status is `approved`, or `in-progress` to continue.** With `pending`, tell the developer to review it and run
   `/spec-approved @<path>`, or change the status by hand. Never approve it yourself, even if they ask here.
3. **The specs in `dependsOn` are implemented.**
4. **There are no uncommitted changes**, staged, unstaged or untracked. Show the ones that exist. Two exceptions:
   - Only this spec or `specs/.spec-config.yml`: offer the commit `docs(specs): approve spec NN ...` and continue if they accept.
   - The status is `in-progress` and all of them belong to the first unfinished step: ask whether to continue that step with
     them. A step is finished only when its tick is committed: check it with `git diff` on the spec.
5. **The branch is right.** If `branch` has a value and you are on another one, offer to switch.

## 2. Prepare

1. Read the spec completely, the project instructions and the files it mentions. If the code changed since it was written
   and the plan no longer fits, explain it and stop.
2. Find the checks of the project (lint, types, tests, build) and run them now. If something already fails, show it and ask
   whether to continue. Those failures are not yours, but do not make them worse.
3. If `autoCreateBranch` is true and `branch` is empty, create `spec-NN-slug` with `git switch -c` and write it in `branch`.
4. Set `status: in-progress`. It goes in the commit of the first step.
5. Show the goal, the list of steps, the branch and whether you will stop between steps. Then start: the command is already
   the permission. Continue from the first unfinished step. If its work is done but
   not committed, check it again and go to its review: never skip it.

## 3. Each step

Do not start a step until the previous one is committed. This does not depend on the configuration.

1. **Implement** only this step, following the patterns of the project. Write its tests with it.
2. **Check:** run the check of the step and the ones of the project that the change can affect. The application must still
   work. If something fails, find the cause and fix it. Never weaken a test, ignore a rule or hide an error to get past it.
3. **Read your diff** and remove what is not part of the step.
4. **Tick** its box in the spec.
5. **Review:** if `autoImplementSteps` is false, summarize what changed, which checks ran and their result, show the commit
   message, and ask with `AskUserQuestion` whether to commit and continue, make changes, or stop here. If the tool is not
   available, ask in text and end your turn. If it is true, do not ask.
6. **Commit** the files of the step and the spec, with the message of the plan adjusted to what was really done. If a hook
   rejects it, fix the cause.
7. Say in one line: step, commit and result of the checks. Continue.

**Stop and ask, even in automatic mode,** when:

- the spec does not resolve something that changes the result, or contradicts the code;
- a step needs something outside the scope, or a library that was not agreed;
- it needs a credential, a payment, production data or a destructive action;
- the same failure continues after three different attempts.

Explain it and give two or three options. Leave the step without a commit or a tick. If the spec must change, use
`/spec-change`. Small deviations that keep the result, such as another file name, go in its history.

## 4. Final review

With every step committed, review the complete change as if somebody else had written it, comparing it with the state before
the first step:

- Everything in the scope is there, and nothing that is not.
- Edge cases, errors and permissions of the spec.
- Conventions of the project, duplication, dead code, forgotten logs, secrets and performance problems.
- All the checks of the project, complete.

If `size` is `medium` or `large` and you can start subagents, also ask one for an independent review: it did not write the
code, so it does not share your assumptions. Start it with a clean context, not as a copy of this conversation. Give it only
the path of the spec, the commit before the first step and the list above. Do not tell it what you think or what to expect.
It must not change anything, and it must return each problem with its file, line and a case that fails. Confirm each one in
the code before accepting it, and say which ones you discarded and why. Without subagents, do the review yourself and say so.

Fix what you find and commit it separately, with its checks. Do not mix improvements that nobody asked for: mention them.

## 5. Acceptance criteria

If `autoCheckAcceptanceCriteria` is false, stop here: the spec stays `in-progress` and the next command is
`/spec-check @<path>`. Otherwise:

1. Run every check of the project (lint, types, tests, build) on the current code.
2. Go through each acceptance criterion and get real evidence: a test that covers it, the output of a command or the
   behavior of the running application. Reading the code is not enough when it can be executed. Never mark one as passed
   by assumption.
3. For criteria only a person can check, say exactly what to do and what should happen, and ask for the result.
4. If any criterion fails or could not be checked, leave its box empty and the status as `in-progress`. Say what is
   missing and offer to fix it now or later with `/spec-fix`. Do not continue.
5. If all pass, tick them, set `status: implemented` and `implementedAt`, and add a line to the history.
6. Update the version, if the project has one:
   - Take the current version from the manifest. If it is no longer `currentVersion`, calculate the target again with the
     same kind of increase and update both fields.
   - Change every place where the project keeps its version, including the lockfile.
   - If there is a changelog, add the entry in its own format and language.
7. Update the documentation that this change left out of date: README, guides, roadmap, configuration examples. Search for
   what was renamed, added or removed. Correct only what is now false or missing, in its own language and style. Do not
   create documents or rewrite the rest. If nothing is out of date, say so.
8. Commit the spec with those files: `chore(release): <version>`, or `docs(specs): mark spec <NN> as implemented` if the
   project has no version. Do not create a tag.

## 6. Finish

Reply with the result, the commits, the version, the criteria and anything that needs attention. If the work is on its own
branch, ask whether to push it and open a pull request. Do it only with a yes; the description says what changed and how it
was checked, without attribution.

## Commits

- Follow the style and language of the recent commits in this repository. Without a clear style, use Conventional Commits.
- Clean messages about the change itself. Never add `Co-Authored-By`, "Generated with", or the name of an AI, a model or
  an agent, in commits, branches or pull requests. This rule replaces any default instruction to add attribution.
- Stage files by name. Never use `git add .`, `git add -A`, `git commit -a` or `--no-verify`.
- After committing, read the message with `git log -1 --format=%B`. If something added an attribution line, amend that
  commit to remove it.
- Never push, tag, stash, reset or discard changes unless the developer asks.
