# Source Control

The **Source Control** tab of the tools panel (`Ctrl+Shift+X`, `Cmd+Shift+X` on
macOS) manages the git repository of the focused terminal: stage, commit,
branches, sync, stashes, merges and rebases, tags, remotes, the commit graph,
publishing to GitHub, and a commit message written by an AI model of your
choice through OpenRouter.

xlr8 runs the `git` command line (and `gh` to publish), so hooks, commit
signing, credential helpers, SSH agents and your git configuration work as in
your terminal. Nothing runs on the UI thread, and at rest no git process runs
(automatic fetch is off by default).

### Before git answers

Staging, unstaging, discarding and committing show in the list at once, and git
does the work behind. If git fails, the list goes back to how it was and a
notice says why, with **Show Output**. A failed commit also gives its message
back; if you had already written another one, **Restore Message** swaps them.
With conflicts left, a commit waits for git as before.

You do not have to wait between actions. They go through three queues:

| Queue | What it runs, one at a time |
| --- | --- |
| `scm-index` | What changes the local repository, and also pull and sync |
| `scm-network` | Push, fetch, publish and the push of tags |
| `scm-read` | Pages of the graph, and the files of a commit or a stash |

So you can stage and commit during a push. Pull and sync wait for the network
queue and hold it. If an action of `scm-index` fails, the ones that were waiting
behind it in that repository do not run, and the notice says how many: a commit
never saves something else than what you saw. Commit & Push is two actions: if
the push fails, the commit stays.

After each action only what it can change is read again: staging a file does not
read the branches or the graph.

## The panel

From top to bottom:

- **Repo header:** the repository's folder, the branch chip (opens the branch
  picker; a detached HEAD shows its hash), `↓N ↑M` against the upstream (a
  click syncs) or **Publish Branch** / **Publish Repository**, `…` (every
  command) and Refresh.
- **Merge / rebase banner** while one is in progress: `Merging <branch>` or
  `Rebasing (3/7)` with **Continue** (disabled while conflicts remain) and
  **Abort**.
- **Message box:** a multiline editor in the interface font, in the size of its hint, three lines high
  and growing to ten before it scrolls. Long lines wrap at the box's width
  (no horizontal scroll); `↑`/`↓` move by visual row. `Ctrl+Enter` /
  `Cmd+Enter` commits, `Ctrl+Z` undoes. The `✦` button writes the message
  with AI.
- **Commit** and `▾`: Commit (Amend), Commit & Push, Commit & Sync. With an
  empty message and nothing changed, the button sends your commits instead:
  **Sync Changes 1↓ 2↑** (pull, then push) when the branch is behind or ahead
  of its upstream, **Publish Branch** without an upstream, **Publish
  Repository** without any remote.
- **Merge Changes** (conflicts), **Staged Changes**, **Changes** and
  **Stashes**, each foldable with its count.
- **Graph** at the bottom: the commit history, resizable by its top edge.

Outside a repository the panel offers **Initialize Repository** (`git init`
in the terminal's folder) and **Clone Repository** (URL, then a folder; a new
terminal opens in the clone).

### Files

Each row shows the file's icon, name, folder, `+N −M` and its status letter
(`M`, `A`, `D`, `R`, `U`, `?`). A click selects it and opens its diff in its
window; `Ctrl+click` (`Cmd+click`) toggles, `Shift+click` extends. Hovering a
row shows Open File, Discard, Stage or Unstage; on a selected row they apply to
the whole selection. Section headers have Stage All, Unstage All and Discard
All. Right click: Open Changes, Open File, Open in your editor, Stage /
Unstage, Discard, Copy path, Copy relative path, Reveal in file manager, Add to
.gitignore.

With the list focused: `↑`/`↓` (with `Shift` to extend), `Enter` opens the
diff, `Space` stages or unstages, `Delete` discards, `Shift+F10` opens the menu.

### Editing in a diff

In **All** and **Unstaged** the new side is the file on disk, and you edit it there with the same [editor](editor.md) as in Files: completion, types, Quick Fixes, colors, formatting, undo and saving.

- A click on the new side puts the cursor there; `Enter` goes to the first change in view. `Esc` goes back to reading, where `[` and `]` jump between hunks. `F7`, `Shift+F7` and `Alt+V` work in both.
- The diff follows what you type a moment later, and your line stays at the same height.
- `F12` to another file opens it in Files, and `Alt+←` comes back.
- A new file and the lines of an SVG can be edited too. A file in conflict is edited as text, without buttons on its hunks. **Staged**, commits, stashes, deleted files, submodules and files over 5 MB or 100,000 lines are read-only, with **Open file** in the header.
- Closing a diff with unsaved changes, or opening another in its place, asks **Save**, **Don't Save** or **Cancel**, unless the file is open elsewhere. Changes from outside follow the same rules as in Files.
- A diff has no replace bar, Problems tray, folding of code or word wrap.

### Hunks

In a diff window, the **Unstaged** view puts **Stage** and **Discard** on each hunk and the **Staged** view **Unstage**.

- **Stage** with unsaved changes saves the file first, without formatting it, and stages only that hunk. xlr8 asks git for the same hunk (`git diff --diff-algorithm=patience -U3`) and applies it with `git apply`; if the file changed meanwhile, a toast says «Hunk changed, refreshing» and the diff is computed again.
- **Discard** is one more edit: the hunk goes back to its old text and `Ctrl+Z` recovers it. Without unsaved changes before, it also saves.
- Stage and Discard of whole files, from the panel, act on the disk. If one has unsaved changes they ask first: **Save and Continue** or **Cancel**.

### Markdown

The diff of a `.md`, `.markdown` or `.mdx` file has a preview button; `Ctrl+Shift+V` (`Cmd+Shift+V`) does the same. Side by side shows both versions with a common scroll; inline, only the new one. The blocks that change have a stripe and a soft background, red in the old one and green in the new one, and `F7`, `]` and `[` jump between them. It works in every diff, and in an editable one it follows the unsaved text. Local images come from the disk.

### Images

The diff of an image, an SVG or a PDF shows its versions, with the same formats
as [Files](editor.md#images-and-pdf): **Before** and **After**, only **Added** or
**Deleted**, or **Renamed, same content**. It works in All, Unstaged and Staged,
and in the diffs of commits and stashes.

- `Alt+V` puts them side by side or one above the other.
- Zoom, dragging, pages and Pause / Play act on both sides at once, with the
  same keys as in Files. Dimensions, size and zoom are under each one.
- An SVG opens with its images; `Ctrl+Shift+V` (`Cmd+Shift+V`) or the header's
  button switches to its lines.
- Right click: Copy image (the side under the pointer) and Copy path. Reveal and
  Open with system viewer show on the side that is the file on disk.
- Up to 64 MB per version. A file kept by Git LFS says so. Other binary files
  show «Binary file changed».

### Discarding

Every discard asks first («Don't ask again» sets
`source_control.confirm_discard` to `false`). Tracked files go back to their
staged version; untracked files are **deleted for good**, and the dialog says
so.

### Committing

- An empty message disables Commit («Message required»); Commit (Amend) with
  an empty message keeps the last one.
- The commit message box supports mouse drag selection (with vertical auto-scroll),
  double-click word selection, triple-click line selection, and right-click
  (`ContextMenu` / `Shift+F10`) for **Cut**, **Copy**, **Paste**, **Select All**,
  **Undo** and **Redo**.
- With nothing staged, `source_control.smart_commit` decides: `"ask"` (stage
  everything and commit? Yes / Always / Cancel), `"always"` or `"never"`.
- Hooks run; a failing hook shows its output in a toast and in Git Output.
- **Undo Last Commit** (`…`) moves the commit back to staged and its message
  to the box; it asks first when the commit is already on a remote.

## Branches

The branch chip (and `Git: Checkout to…`) opens a picker with fuzzy search:
**Create new branch…**, **Create new branch from…**, then the local branches
(with `↓N ↑M` and the age of their last commit), the remote ones and the tags.
A remote branch creates a local one tracking it; a tag leaves HEAD detached.
When local changes would be overwritten, a dialog offers **Stash & Checkout**
(the stash stays) or **Migrate Changes** (stash, checkout, pop; conflicts land
in Merge Changes).

`…` › Branch: Create, Create from, Rename, Delete (asks before deleting a
branch that is not merged), Publish, Merge into current, Rebase current onto.

## Sync, remotes and tags

- The sync button pulls then pushes; without an upstream it publishes the
  branch (`git push -u`).
- `…`: Pull, Pull (Rebase), Push, Push (Force with Lease, asks first), Fetch,
  Fetch (Prune), Fetch All Remotes, Sync.
- Remotes: Add, Remove (asks first), Rename. Without an upstream, `origin` or
  the only remote is used; with several and no `origin`, a picker asks.
- Tags: Create (on HEAD; with a message it is annotated), Delete (local, asks
  first), Push Tags.
- Network operations can be cancelled from the status line (the git process and
  its children are killed). They stop after 300 s.
- `source_control.auto_fetch_minutes` fetches every N minutes while the window
  is focused and nothing else runs (`0`, the default, turns it off).

### Credentials

The tools panel (Files, Source Control, API and the browser) can be dragged as
wide as the window allows: the terminals keep 200 px.

Every git command keeps your credential helper and SSH agent. xlr8 sets
`GIT_TERMINAL_PROMPT=0` and `SSH_ASKPASS_REQUIRE=never` with no stdin, so no
process ever waits for a password nobody can type. When an operation fails for
lack of credentials (or times out), the toast offers **Run in Terminal**: a new
terminal in the repository runs the same command so you can sign in.

URLs with credentials inside (`https://user:token@host/…`) are redacted in Git
Output, toasts and dialogs.

## Merges, rebases and conflicts

Conflicted files are listed in **Merge Changes**. Open one to see its markers,
or open it in your editor, then **Accept Ours**, **Accept Theirs** (`git
checkout --ours/--theirs` and `git add`) or **Mark Resolved** (`git add`).
Continue finishes the merge (`git commit --no-edit`) or the rebase step (`git
rebase --continue`) without opening an editor; Abort goes back. A pull that
stops on conflicts enters the same flow.

In a rebase, git's «ours» is the branch being rebased onto and «theirs» the
commit being replayed.

## Stashes

The Stashes section lists each entry (`stash@{n}`, message, age) with Apply,
Pop and Drop (asks first) on hover; a click shows its files, and a file opens
the stash's diff. `…` › Stash, Stash (Include Untracked), Apply Latest Stash,
Pop Latest Stash; the message is optional.

## Graph

The Graph section shows the history of the current branch and its upstream
(**Current**) or of every ref (**All**), with lanes, merge points, and badges
for HEAD, local branches, remote branches and tags. A row's tooltip has the
full hash, the author and email, the date and the whole message. A click lists
the commit's files with `+N −M`; a file opens its diff against the first parent
(against the empty tree for the first commit). Pages of
`source_control.graph_page_size` commits load as you scroll; the bar has Fetch,
Pull, Push and Refresh.

## Publishing to GitHub

A repository without remotes shows **Publish Repository**: a name (the folder's
by default; `org/name` works), an optional description and **Private** (the
default) or **Public**. xlr8 runs `gh repo create <name> --private|--public
--source=. --remote=origin --push` with the [GitHub CLI](https://cli.github.com).
Without `gh` the dialog links to its install page; with `gh` signed out it
offers **Sign in with gh** (a terminal with `gh auth login`). Both offer **Add
Remote…** for any other host.

## AI commit messages (OpenRouter)

1. In **Settings › Source Control**, paste your OpenRouter API key and
   **Save**: it goes to the OS keyring (Windows Credential Manager, macOS
   Keychain, the Secret Service on Linux), never to `config.json`, logs or
   exported settings. Without a key there, `OPENROUTER_API_KEY` is used; the
   page says where the key comes from.
2. Pick a **Model**: the list is OpenRouter's (name, id, context and price per
   million tokens), cached for 24 hours, with fuzzy search; you can also type
   an id. **Test** sends the smallest request to check the key and the model.
3. Press `✦` in the message box (or `Git: Generate Commit Message`). The
   message streams in; press the spinner to cancel. If the box had text,
   `Ctrl+Z` brings it back.

What is sent: the staged diff (with nothing staged, the unstaged diff and the
names of the untracked files), cut to `source_control.ai.max_diff_kb` KB (with
the full file list when cut), and the subjects of the last
`source_control.ai.recent_commits` commits as a style guide. Files that look
like secrets (`.env*`, `*.env`, `.dev.vars*`, `*.pem`, `*.key`, `id_rsa*`, `id_ed25519*`, `*.p12`,
`*.pfx`) are sent **by name only**. The request carries only your key and the
`X-Title: xlr8` header. The bundled prompt asks for Conventional Commits in
English; `source_control.ai.system_prompt` replaces it.

Errors (no credits, unknown model, rate limit, network, 60 s timeout) show
OpenRouter's message in a toast.

## Git Output

Every git (and gh) command xlr8 runs — reads and writes — is logged in memory
(the last 1,000, each with time, folder, command, exit code and up to 64 KB of
output). **Show Git Output** (`…`, the palette, or the «Show Output» link of an
error toast) opens it in a read-only window.

## Settings

See [configuration.md](configuration.md) for `source_control.*` and
[shortcuts.md](shortcuts.md#source-control) for the keys and palette commands.
