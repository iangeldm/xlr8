# SSH profiles

Save the hosts you connect to as profiles and open them like any other shell. xlr8 runs
the system's `ssh`, so `~/.ssh/config`, `known_hosts` and your agent apply as always, and
adds blocks, the remote folder and command status without touching the host's dotfiles.

> **SSH** is an [extension](extensions.md): turn it on in **Extensions** first.

With it off, its profiles leave the menus and nothing reads `~/.ssh/config`. The SSH
tabs that were open keep their output, and offer **Turn on**. Your own `ssh` in a terminal
always works.

## Requirements

- An OpenSSH client. xlr8 takes `ssh` from `PATH`, and on Windows falls back to
  `%SystemRoot%\System32\OpenSSH\ssh.exe`. To use another one (for example Git for
  Windows'), set `ssh.command` to its path. Without a client the SSH profiles show
  «OpenSSH client not found».
- For the shell integration, the host needs a POSIX `/bin/sh`, `base64` (or `openssl`),
  `gzip` and `mktemp`, and a login shell that is `bash`, `zsh` or `fish`. Otherwise the
  login shell opens in classic mode.

## Adding a host

**Settings › SSH › New host**, or in `config.json`:

```json
{
  "profiles": [
    {
      "name": "api-prod",
      "ssh": {
        "host": "api.example.com",
        "user": "deploy",
        "port": 2222,
        "identity_file": "~/.ssh/id_ed25519",
        "remote_cwd": "/srv/api",
        "forwards": [{ "kind": "local", "listen": "5432", "target": "localhost:5432" }],
        "remember_password": false
      }
    }
  ],
  "ssh": { "command": null, "read_ssh_config": true }
}
```

Only `host` is required. A profile with `ssh` ignores `command` and `args`. Set
`"integration": "off"` to open the login shell with nothing injected.

A `host` or `user` that starts with `-` or holds spaces is refused, so it can never be
read by `ssh` as an option.

## Hosts from `~/.ssh/config`

Every `Host` without `*`, `?` or `!` appears as `SSH: <alias>`, `Include`d files
included. They run `ssh -t <alias>`, so everything in the file applies. `Match` blocks
are skipped. The file is read each time a list of hosts opens, never at startup.

- A profile in `config.json` with the same name replaces the imported one.
- `{ "name": "SSH: <alias>", "hidden": true }` hides it.
- **Copy to xlr8** in Settings makes an editable profile of it.
- `"ssh": { "read_ssh_config": false }` turns the import off.

## Opening a host

From the profile menu (section **SSH**), the palette (**New Tab: SSH: …**) or
`xlr8 --profile api-prod`. `xlr8 --list-profiles` marks them with `(ssh)`.

The tab is titled `user@host`, then `host:~/dir` once the host reports its folder. A grey
dot means it is still connecting. Splitting or duplicating it opens the same host in the
same remote folder.

## What works on the host

Blocks, command text, status and exit code, the built-in input editor, and history and
statistics (without a project). Git, Files, the Project tab, project search, dropped
files and `file://` links ignore SSH tabs: those paths are on another machine.

### What xlr8 leaves on the host

The command that `ssh` runs carries the integration scripts. It unpacks them into a
`mktemp` directory with mode `700` under `$TMPDIR`, and the shell deletes it once loaded.
No dotfile changes. If the connection drops before that, the directory stays until the
system cleans `$TMPDIR`; it holds no secrets.

The nonce that authenticates command marks is sent over the terminal, not on the command
line, so `ps` does not show it.

## When the connection ends

- `exit` with status 0 closes the tab.
- Any other exit keeps the output and shows **Connection to … closed · Reconnect**.
  `Enter` or the button reconnects in the same folder. There are no automatic retries.
- **Shell integration did not start** means the host could not run the bootstrap (a
  Windows host, for example). Reconnect without integration, or choose **Always use
  classic mode for this host**.

Restored sessions bring SSH tabs back **disconnected**: nothing connects until you ask.

## Passwords and passphrases

By default `ssh` asks in the terminal and uses your agent. With **Remember password**
(Settings › SSH) the password and the key's passphrase are kept in the system keyring
(Windows Credential Manager, macOS Keychain, Secret Service on Linux) and typed when
`ssh` asks. They are never written to `config.json`, the saved session or the log.

xlr8 only answers during authentication, only to
`user@host's password:`, `(user@host) Password:` and `Enter passphrase for key '…':`
naming this profile's host, and each secret once per connection. After you type anything,
or once the shell is up, it answers nothing. If a saved secret is rejected you are told
to update it.

## Port forwarding

`forwards` takes `local` (`-L`), `remote` (`-R`) and `dynamic` (`-D`) entries, passed to
`ssh` when it connects. The status bar shows `⇄ N`; click it for each forwarding's state,
**Copy address** and **Open in Browser** (local ones). Local ports are checked only when
that popover opens. Changes to the list apply on the next connection.

## Not included

SFTP, remote files or git, port forwards without a tab, automatic reconnect, `mosh`,
integration on Windows hosts or in remote `nu` and `tcsh`, and integration in an `ssh`
typed by hand in a local tab.
