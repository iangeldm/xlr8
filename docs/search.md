# Search and replace in the project

Find and replace text in every file of the project without leaving xlr8
(SPEC 35, `v1.11.0`). Nothing is read until you search, and everything is freed
when you close the tools panel.

## Open it

`Ctrl+Alt+F` (`Cmd+Shift+F` on macOS) opens **Files › Search** with the field
focused. A one line selection in the focused window fills it. The **Search in
project** button in the header of Files does the same with the mouse. The arrow
**Back to files**, or `Esc`, goes back to the tree; the search keeps its text,
options, results and position for when you return.
`Ctrl+Shift+F` still searches the terminal's output.

The project is the one of the [quick search](project-panel.md): the git root of
the focused terminal's folder, or the folder itself. It shows above the results.

## Search

Type and press `Enter`. Nothing runs while you type.

| Option | Button | Effect |
| ------ | ------ | ------ |
| Match Case | `Aa` | `Foo` does not match `foo` |
| Whole Word | `ab` | Only matches that are not part of a longer word |
| Use Regex | `.*` | The text is a regular expression |

`…` shows **Include** and **Exclude**: `.gitignore` style globs separated by
commas, like `*.rs, src/ui/`. **Include** never brings back ignored files.

- The walk is the one of the file tree: `files.show_hidden` and
  `files.respect_gitignore` count, and symlinks are not followed.
- Binary files and files over 5 MB are skipped; the summary says how many large
  ones.
- A match never crosses a line break.
- Files with unsaved changes are searched as they are in the editor.
- It stops at 10,000 matches. **Stop** ends it earlier.

The regular expressions are those of the Rust
[`regex`](https://docs.rs/regex) crate: no lookaround and no backreferences.

## Results

Grouped by file, sorted by path. Click a match, or press `Enter` on it, to open
the file at that line with the match selected.

| Key | Effect |
| --- | ------ |
| `↑` `↓` | Move through the results |
| `←` `→` | Fold and unfold a file |
| `Enter` | Open the match |
| `Tab` | Next field |
| `Esc` | Back to the terminal |

## Replace

The chevron beside the field opens **Replace**. Each match then shows the old
text struck through and the new one. With **Use Regex**, `$1` and `${name}`
insert the groups and `$$` is a `$`; without it the text is literal.

Replace one match, one file, or **Replace All** (which asks first). `×` takes a
match or a file out of the list, and what is not in the list is not touched.
**Replace All** is off while searching and after reaching 10,000 matches: narrow
the search.

- Only the bytes of each match change: line endings, BOM and encoding stay.
- A file that changed since the search is left alone.
- A file open with unsaved changes is changed in its tab, as one `Ctrl+Z` step,
  and is not saved.
- **Undo Replace** puts back the files the last replacement wrote, while the
  search is open. A file modified after is left as it is.

If xlr8 closes in the middle of a replacement, each file is whole, old or new,
but **Undo Replace** is gone. Replace with a clean `git status` when it matters.
