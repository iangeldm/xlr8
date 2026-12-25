---
name: spec
description: Turns an idea into a complete spec. Studies the project, asks the questions that matter and writes specs/NN-slug.md with the technical solution, the steps and the acceptance criteria, without touching the code. Use it before building a feature.
argument-hint: "<what you want to build>"
disable-model-invocation: true
allowed-tools: Read, Glob, Grep, Edit, Write, AskUserQuestion, Bash(git status:*), Bash(git log:*), Bash(git diff:*), Bash(git show:*), Bash(git branch:*), Bash(ls:*), Bash(cat:*), Bash(date:*), Bash(echo:*), WebSearch, WebFetch
---

# /spec

Turn the idea into a spec so complete that whoever implements it does not have to decide anything. Reply in the language the developer uses. **Do not
write or change code.** The only files you may create are the spec and its configuration.

## Any agent

- Follow this skill only if the developer asked for it by name, such as `/spec` or `$spec`.
  If you loaded it on your own, stop and suggest it instead.
- Some agents do not fill in the data below. If you see a placeholder instead of the arguments, use what the developer wrote
  with the command. If you see a command instead of its result, run it, or its equivalent in your shell, before continuing.
- If you do not have a tool named here, use your equivalent. Without `AskUserQuestion` or a similar one, or if it
  fails, write the questions as a numbered list with lettered options and end your turn. Never answer them yourself.
- Commands are written `/name`. If your agent uses another form, such as `$name` in Codex, write them that way.

## Data

Idea: $ARGUMENTS

Today:
!`date +%F`

Existing specs:
!`ls specs/ 2>/dev/null || echo "The specs/ folder does not exist yet"`

Configuration:
!`cat specs/.spec-config.yml 2>/dev/null || echo "No file: use the defaults"`

Recent commits:
!`git log --oneline -15 2>/dev/null || echo "No history"`

## 1. Study the project

Do this before asking anything, in proportion to the size of the idea:

- Instructions and conventions: `CLAUDE.md`, `AGENTS.md`, `README.md` and the guides they mention.
- Technology: manifest, lockfile, configuration, scripts, and the current version of the project.
- The code this will touch, a similar feature to imitate, and how things are tested here.
- The last two specs, and any related one, for their language and level of detail.

Then think as if you were going to implement it now: which files change, what could break, what already exists that can be
reused, and what the idea does not say. If a new library seems necessary, look at its official documentation for the
current version and its compatibility with this project. If you cannot access it, say that the version is unverified.

Say so and stop if the idea is empty (ask for one sentence), if it already exists, or if it is so small that it needs no
spec. If it contains several independent features, propose how to split it and start with the first one.

## 2. Ask

This is the most important part. Doubt what you think you understood: a wrong assumption becomes wrong code.

Start with two or three lines: what you understood and what you found that matters. Then ask with `AskUserQuestion`:

- Up to 4 related questions per round, the ones that change the most first. The next round depends on the answers.
- 2 to 4 concrete options each, the recommended one first with its reason, and the real consequence of each one in this
  project. The tool already adds a free answer.
- If the tool is not available, write a numbered list with lettered options, and end your turn to wait for the answers.

Ask only what the project does not answer. Consider: scope and what stays out, exact behavior, data and existing data,
permissions, errors and limits, interface states, libraries and technologies, integrations, performance, privacy and how it
will be tested. Skip what clearly does not apply.

The difference between a question that helps and one that does not:

- Bad: "How should errors be handled?" It is open, and passes the work to the developer.
- Good: "If no advisor is free, what happens to the chat? (a) It waits and the next free advisor gets it: nobody is
  overloaded, but it can wait for hours. (b) It goes to the one with the fewest chats: immediate, but it exceeds the limit
  of 5 in `src/advisors.js`."
- Bad: "Which test library do you want?" when the project already uses one.

Do not only collect answers. Point out contradictions between them, explain when something has a better alternative or a
risk the developer may not see, and say which assumptions you are making so that they can be corrected.

Continue until you can answer these without assuming anything:

1. Which files appear or change?
2. What are the first and the last step?
3. How is it proved that it works?
4. What happens when something goes wrong?

A small change may need one round; a large one, several. If the developer wants to stop earlier, list what remains open,
recommend an answer for each, and record in the spec that they were decided that way.

## 3. Write the spec

Read `template.md`, in the same folder as this file (`${CLAUDE_SKILL_DIR}`), and follow it.

- **Name:** `specs/NN-slug.md`, with the next free number (two digits; `08b` counts as 8) and a short slug. Never overwrite.
- **Language:** field names and values such as `status` in English. The rest, in the language of the existing specs or, if
  there are none, the developer's.
- **Status:** always `pending`, whatever the developer says in the conversation.
- **Version:** recommend the target with SemVer from the current one. Patch for a fix or an internal change, minor for a new
  feature, major if it breaks something others use. Below 1.0.0, follow the project's habit. `null` if it has no version.
  Do not add steps or criteria for the version or the changelog: closing the spec updates them.
- **Configuration:** if `specs/.spec-config.yml` does not exist, create it as shown below. If it exists, keep its values and
  add only the missing keys. Key names are not case-sensitive.

```yaml
# Create a branch (spec-NN-slug) before implementing.
autoCreateBranch: false

# Continue with the next step without waiting for a review. Each step is committed in both cases.
autoImplementSteps: false

# When the steps are finished, check the acceptance criteria and mark the spec as implemented.
autoCheckAcceptanceCriteria: true
```

## 4. Review it

Read the file again as if you had not been in the conversation, and correct it:

- Every requirement in the scope is in a step, and every criterion is covered by one.
- The paths exist or are marked as new. The commands exist in the project.
- Each step leaves the application working and fits in one commit.
- Nothing is vague ("works well", "handles errors"), and no decision is left for the implementation.

## 5. Finish

Reply briefly with the path, the recommended version and why, the number of steps, the main risk, and the next command:
`/spec-approved @specs/NN-slug.md`. Mention `/spec-change` for corrections. Do not offer to implement it, and stop.
