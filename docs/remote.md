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

- **Sessions** lists your groups and terminals. You can create a terminal (the
  computer keeps its focus) and close one. The last terminal cannot be closed.
- **Terminal** shows the screen live, with up to 1,000 lines of history. A key
  bar has Esc, Tab, Ctrl, Alt, the arrows, Ctrl+C, `|`, `/` and `~`. Ctrl and
  Alt apply to the next key; tap twice to lock them. The command field sends
  several lines at once.
- Swipe on the terminal's title to go to the next or previous terminal. On a
  computer, `Alt+↑` and `Alt+↓` do it and the keyboard goes to the open one.
- **Copy** opens the screen and history as plain text. **Paste** sends the
  phone's clipboard.
- **Fit to my screen** gives the terminal the phone's size. Typing in it on the
  computer, **Take back**, leaving the terminal or disconnecting gives the
  computer its size back.
- **Settings** has the font size, fit to width, the lock, the device name and
  **Forget this computer**.

The **Remote** button in the title bar opens Settings › Remote; its icon turns
blue while a phone is connected. Disconnect the phone or turn Remote off from
that page. **Stop Remote** is also in the command palette (`remote_stop`, no
default shortcut).

## Commands: history and favorites

Since 1.9. **Commands** lists up to 100 entries of xlr8's history, ordered as
`Ctrl+R` with a bonus for the open terminal's project; xlr8 does the filtering.
Tapping an entry copies it to the command field and **nothing runs until you
press Send**. It needs full control.

The star keeps a favorite on the phone (up to 100), never on the computer.
Favorites show without a connection and **Forget this computer** deletes them.
The tab says when the history is paused or turned off.

## Blocks

Since 1.9. A terminal's **Blocks** button lists its last 50 commands with their
status, exit code, duration and folder. Opening one asks for its output as plain
text: at most the last 500 lines and 256 KB. **Copy command**, **Copy output**
and **Run again** (fills the command field; not on read-only devices).

Blocks need [shell integration](shell-integration.md). An output that already
left the scrollback is gone, and none can be read while a full-screen program
is open. An open list is updated at most every 500 ms.

Commands and Blocks need xlr8 1.9 on the computer. The web app keeps working
with older versions without them.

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
| A read-only device | The server, not the app, refuses everything that types, creates, closes or resizes, and the history. It can read blocks and their output. |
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
content. The history and block output are sent only when the phone asks, and
the only thing the phone keeps of them are the favorites you mark. The pairing
code travels in the part of the link after `#`, which
browsers do not send to servers.

## Limits

xlr8 cannot wake a sleeping computer or keep it awake. Images and mouse input
in terminal programs are not sent to the phone. Changing the web app's address
would invalidate every pairing.
