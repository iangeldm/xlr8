# Tool logos

`svg/` holds the official logos of the tools xlr8 recognizes, as collected by
[svgl](https://github.com/pheralb/svgl) (MIT for the collection). Each file
is the owner's artwork, unchanged; the Go logo is drawn in Go Blue
(`#00ADD8`, go.dev/brand) and the light variant of the Copilot logo in black,
as their brand guidelines show them. `scripts/brands.py` packs them into the
`*.bin` files the interface draws.

Editors and database engines (SPEC 39), also unchanged:

| File | Source |
| --- | --- |
| `vscode`, `sublime`, `vim`, `zed_dark`, `zed_light`, `windsurf_dark`, `windsurf_light`, `postgresql` | svgl |
| `neovim` | svgl; the Neovim mark, by Jason Long, CC BY 3.0 |
| `intellij`, `rustrover`, `webstorm`, `pycharm`, `goland`, `clion` | [JetBrains brand assets](https://www.jetbrains.com/company/brand/) |
| `helix` | [helix-editor/helix](https://github.com/helix-editor/helix) `logo.svg`, MPL-2.0 |
| `sqlite` | [devicon](https://github.com/devicons/devicon) (MIT for the collection): the feather without the name |

Notepad++, Kate and GNOME Text Editor (gedit) keep a generic icon: their
artwork is under the GPL or the LGPL, which does not fit inside xlr8's MIT
binary. Windows Notepad has no published logo.

The logos are trademarks of their owners. xlr8 shows them only to say which
tool runs in a session or produced a statistic, or which editor or database
an item opens; it is not affiliated with or endorsed by them.
