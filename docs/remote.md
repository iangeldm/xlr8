# Remote: your terminals on your phone

Remote shows xlr8's terminals live in a web app on your phone and lets you
type in them, over your own [Tailscale](https://tailscale.com) network. It is
off until you turn it on.

> **Whoever uses it can run any command on your computer.** Only pair devices
> you hold, and read [the threat model](#threat-model) first.

## What you need

- Tailscale installed and signed in on the computer and on the phone, in the
  same tailnet.
- MagicDNS and HTTPS certificates enabled for the tailnet (xlr8 shows the link
  when they are not).
- On Linux, permission to manage Serve:
  `sudo tailscale set --operator=$USER`.

Tailscale's certificate publishes the computer's name in public certificate
logs. Give the computer a neutral name.

## Turn it on

0. Turn on the **Remote** [extension](extensions.md). It opens nothing by itself;
   turning it off later cuts the phone and removes the route, and keeps the
   approved devices.
1. Settings → **Remote** → **Turn on Remote…**.
2. xlr8 shows the command it will run and runs it when you confirm:

   ```text
   tailscale serve --bg --https=8443 http://127.0.0.1:47710
   ```

xlr8 never replaces a route that already uses that HTTPS port (change
`remote.https_port` instead), and does not start while the port is public
through Tailscale Funnel. Only the window that owns the saved session runs
Remote. It starts again with xlr8, after the first frame.

## Pair the phone

1. On the phone open `https://xlr8-terminal-website.vercel.app/remote`. On an iPhone,
   first add it to the home screen (Share → Add to Home Screen) and open it
   from there: the installed app keeps its own data.
2. In xlr8 press **Pair a device**. A QR code, the computer's address and a
   10-character code appear. The code works once and for two minutes.
3. In the app press **Scan QR**, or type the address and the code.
4. On the computer choose **Full control**, **Read only** or **Deny**. Without
   an answer in 60 seconds the device is denied.

Up to 10 devices can be paired; one is connected at a time.

## Use it

On a phone the views are tabs at the bottom; on a computer they are tabs above the terminal, with the sessions at the left. Sessions and Settings open from the terminal's title.

| View         | What it does                                                                        |
| ------------ | ----------------------------------------------------------------------------------- |
| **Terminal** | The screen live, its keys and the command field. Blocks of past commands.           |
| **Files**    | The project's folders, a viewer and **Download**.                                   |
| **Changes**  | Changed files with their diffs, and the commit graph.                               |
| **Project**  | Saved commands, tasks, missing `.env` keys, history and favorites.                  |
| **Web**      | The servers your terminals run.                                                     |

Files, Changes, Project and Web need **Full control** and xlr8 1.9.

## The terminal

- Each session shows the logo of what it runs, as on the computer.
- Drag to scroll the history. On a full-screen program such as `less` or `vim`, the drag scrolls the program.
- Long press to select, move the two handles and tap **Copy**. The screen stays live.
- **Stop** interrupts what runs and **Restart** runs it again.
- On a phone, **More** (`…`) holds **Restart**, **Copy**, **Paste** (the phone's clipboard) and **Refresh**; on a computer they are in the bar.
- The key bar has `Esc`, `Tab`, `⇧Tab` (Shift+Tab, which agents change mode with), `Ctrl`, `Alt`, the arrows and more. Hold an arrow to repeat it; tap `Ctrl` or `Alt` twice to lock it.
- A terminal you open takes the size of your screen. **Fit to my screen** does the same by hand; typing on the computer, **Take back** or leaving gives the size back.
- Swipe on the title to change terminals; `Alt+↑` and `Alt+↓` on a computer.

### Blocks

The **Blocks** button swaps the live screen for the last 50 commands: status, exit code, duration and folder. Open one to read its output (at most 500 lines or 256 KB), then **Copy command**, **Copy output** or **Run again**, which only fills the command field. Blocks need [shell integration](shell-integration.md).

SSH terminals are shown and controlled like any other. Files, changes and project are
not offered for them: those folders are on another machine.

## Files

The folder of the terminal's project, or the terminal's folder. Nothing outside it can be read. Code with line numbers, Markdown rendered or as source, images, video, audio and PDF. **Download** brings any file up to 200 MB to the phone. Nothing can be edited. `.env` files show with their values hidden until you tap the eye; this only covers the screen, the file does reach the phone.

## Changes

Staged and unstaged files with `+` and `−` lines and their diff, and the last 200 commits of every branch. Open a commit to read its message, files and diffs. Read only. The diff of a `.env` shows its keys only: the computer removes the values before sending it. `project.hide_env_values: false` sends it whole.

## Project

- **Run:** saved commands (project, repository and global) and tasks from `package.json`, Cargo, `make` and `just`. A tap asks for the `{{variables}}` and fills the command field; **nothing runs until you press Send**. Commands that use `{{env.NAME}}` run only on the computer.
- **History:** up to 100 entries ordered as `Ctrl+R`, with a filter and favorites kept on the phone.

> The history can hold secrets typed in a command. A command that starts with a
> space is never stored.

## Web

The ports your terminals listen on, each with **Kill process**. To open one, turn on **Settings › Remote › Share local servers** on the computer (off by default) and tap **Share**, then **Open**: xlr8 publishes that port with Tailscale Serve and your phone loads the real page at `https://<computer>.<tailnet>.ts.net:<port>`.

- A shared port is reachable by **anyone in your tailnet**, without a password. It is never public: xlr8 does not use Funnel.
- **Stop sharing**, turning the setting off or turning Remote off removes it.
- Some servers refuse unknown host names. With Vite, add the name to `server.allowedHosts`.

## The lock

In the app's Settings you can require Face ID, a fingerprint or the device PIN.
It is asked when connecting, unless the phone was unlocked and connected less
than five minutes before. The computer verifies every unlock. You can also
remove it from xlr8's device list.

## If you lose the phone

1. In xlr8: Settings → Remote → **Revoke** that device. An open connection is
   cut at once.
2. If you cannot reach the computer, remove the phone from your tailnet in the
   Tailscale admin console: it can no longer reach the computer at all.

## Threat model

**What protects you**

| Threat | Defense |
| ------ | ------- |
| Someone on the internet | The server listens only on `127.0.0.1`. Tailscale Serve publishes it to your tailnet only; Funnel requests get 403 and Remote refuses to start with Funnel on. |
| Another machine or process in your tailnet, or on your computer | Every connection signs a fresh challenge with the device's private key, bound to this computer's address. Only paired devices get anything; before that no title, path or output is sent. |
| Another web page in a browser | The `Origin` header must be the web app's. |
| Guessing the pairing code | 50 bits, single use, two minutes, five tries; then ten failures in a minute block attempts for five. Pairing still needs your approval on the computer. |
| A read-only device | The server, not the app, refuses everything that types, creates, closes or resizes, the history, and Files, Changes, Project and Web. It can read terminals, blocks and their output. |
| A path from the phone leaving the project | Paths are resolved and compared with the project's real folder; `..`, absolute paths and links out of it are refused. |
| A flood of connections or data | At most 4 unauthenticated connections, 5 s to authenticate, 8 KB of headers, 1 MB per message, bounded output queues. |
| A secret in the logs | Codes, keys, challenges and terminal content are never logged. |
| An imported settings file | The `remote` block is never exported or imported. |

**What does not protect you**

- **The web app is served by Vercel.** Whoever could publish a malicious
  version of it could control the computer of anyone who opens it. It loads no
  third-party scripts, runs under a strict Content-Security-Policy and pins its
  dependencies, but you trust that deployment. Protect the GitHub and Vercel
  accounts with two-factor authentication.
- **An unlocked, stolen phone** with a paired app can use it until you revoke
  it. Turn the lock on.
- **The history can hold secrets** you typed in a command. A full-control
  device can read all of it, every project's. Start a command with a space to
  keep it out, or turn the history off.
- **A full-control device can read every file of an open project**, secrets
  included (it could already print them in the terminal).
- **A shared local server has no password**: anyone in your tailnet can open it
  while it is shared. Sharing is off by default.
- **Malware already on the computer** has your user's control anyway.
- TLS ends on your computer; only the last hop, over `127.0.0.1`, is not
  encrypted. There is no second layer of end-to-end encryption.

## Stop, restart and selecting text

**Stop** sends `Ctrl+C`, and a second one if the program is still running (agents
need it). **Restart** stops it and runs the same command line again once the
prompt is back; it needs shell integration, which is how xlr8 knows the command.
A long press (or **Copy**) shows the terminal's text to select.

While a phone sizes a terminal, the computer shows it as a column of that size in
the middle of its window, with **Take back**.

## Privacy

Terminal content travels through your Tailscale network between your computer
and your phone. Vercel only serves the web app's files and receives no terminal
content. The history, block output, files, diffs and project information are
sent only when the phone asks, and
the only thing the phone keeps of them are the favorites you mark. The pairing
code travels in the part of the link after `#`, which
browsers do not send to servers.

## Limits

xlr8 cannot wake a sleeping computer or keep it awake. Images and mouse input
in terminal programs are not sent to the phone. Changing the web app's address
would invalidate every pairing.
