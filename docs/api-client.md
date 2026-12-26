# API client

A Postman-style client inside xlr8 (SPEC 28, `v1.6.0`): save the endpoints of
a project, send them to any URL and read the answers next to the terminal
that runs the server. Until it is opened it costs nothing: no state, no
threads and no redraws.

> **API Client** is an [extension](extensions.md): turn it on in **Extensions** first.

## Opening it

- The **API** tab of the tools panel.
- The command palette: `API: Open Panel`, `API: New Endpoint`, `API: Import…`,
  `API: Change Environment` and `API: Send`.
- `toggle_api_panel` (no default shortcut; set one in Settings › Keybindings).

## Projects, folders and endpoints

A **project** holds folders (nested without limit), endpoints, environments and
project variables. The panel's header picks the project and the active
environment; its menu creates, imports, renames, moves and deletes. In the tree
you can create, rename (`F2`), duplicate, delete (`Del`, with confirmation),
drag to move or reorder, and filter by name or URL.

Clicking an endpoint opens its own window in the mosaic. Changes are saved
0.5 s after you stop typing; the title shows `●` until then. Endpoint windows
are not restored when xlr8 restarts.

## The panel

The project card drops the list of projects, with **New project**, **Import…**,
**Environments…**, rename, move to the repository and delete. Under it are one
button per environment (click the active one to let it go), **New request**, new
folder, import and the search. Each request shows its method and each folder how
many requests it holds; right-click one to open it, copy its URL or cURL,
rename, duplicate or delete it. When a server is listening in your terminals,
**Use it** at the bottom makes a request to it.

## Layout

In a wide window the request sits on the left and the response on the right.
In a narrow one (several windows open) the response goes below and takes the
rest of the height. Drag the divider to resize either way. Each part scrolls on
its own, so scrolling the response never moves the request.

Right-click a field, the body or the response to cut, copy, paste, select all
or find. Endpoint windows can be maximized or moved to a window of their own.

## Where projects are stored

One JSON file per project ([schema](../schemas/api-project.schema.json)):

| Location | Path |
| -------- | ---- |
| Local (default) | `<data_dir>/api/projects/<project_id>.json` |
| Repository | `<repo>/.xlr8/api/<slug>.json` |

The panel lists the projects of `.xlr8/api/` of the active session's
repository. **Move to repo** shares a local project; **Copy to local** takes a
private copy. What is yours never goes to the repository: the active
environment, captured values, the pinned port and the expanded folders
(`<data_dir>/api/local/`), and the response history
(`<data_dir>/api/history/`).

A file with a newer `format` opens read-only; an invalid file (a merge
conflict, for example) is listed as unreadable and never overwritten.

`<data_dir>` is `%LOCALAPPDATA%\xlr8` on Windows, `~/.local/share/xlr8` on
Linux and `~/Library/Application Support/xlr8` on macOS.

## The request

- Methods: `GET`, `POST`, `PUT`, `PATCH`, `DELETE`, `HEAD`, `OPTIONS`.
- `:name` segments of the path are **path params**; the query string and the
  **Params** table stay in step both ways.
- **Body:** none, JSON (highlighted, checked, **Format**), text (with its
  `Content-Type`), urlencoded, form-data (text and file fields) or a binary
  file. Files are streamed from disk.
- **Auth:** inherit (default), none, Bearer, Basic or API key (header or
  query). `inherit` walks up the folders to the project, and the window says
  where it comes from.
- **Options** per endpoint: time limit, response limit, redirects and *accept
  unverified certificates* (an orange **TLS not verified** mark stays on the
  URL bar, the response and the history).

Send with the button or `Ctrl+Enter` (`Cmd+Enter` on macOS, `api_send`), only
while an endpoint window has the focus. `Esc` or the button cancels. Four
requests run at once; the next ones show **Queued**.

## Variables and secrets

Write `{{name}}` anywhere in the URL, params, headers, auth or body; typing
`{{` opens the list. `\{{` writes a literal `{{`. Resolution order: active
environment, then project, then the dynamic ones:

| Variable | Value |
| -------- | ----- |
| `{{$port}}` | The latest port listening in the session's terminals; the **Port** chip pins another. |
| `{{$timestamp}}` | Unix seconds. |
| `{{$uuid}}` | A UUID v4. |

`{{env.NAME}}` reads `NAME` from a `.env` file, read when you send: the one
chosen in the [Project panel](project-panel.md) for a repository project, else
the focused terminal's. Its value is shown as `••••`, and history and **Copy as
cURL** keep `{{env.NAME}}`.

Values are not expanded again. Unresolved names are underlined in red and
counted next to **Send**; the request can still be sent.

Bearer tokens, Basic passwords, API key values, the proxy password and every
variable marked **secret** go to the system keyring (service `xlr8`), never to
a file. Without a keyring (Linux without a Secret Service) they are kept in
memory until xlr8 closes, with a warning.

## The response

Status, time, size and the redirect chain, then **Body** (formatted,
highlighted, foldable, with its search box above it, also `Ctrl+F`),
**Headers**, **Captures** and **History**. A binary
body shows its type and size. Past the limit (50 MB) the body is cut and
**Save full to file** sends the request again, streaming to disk (it asks first
for `POST` and `PATCH`).

### Captures

Rules `variable ← source` run on every 2xx answer. The source is a simple JSON
path (`$.data.token`, `$.items[0].id`, `$["a key"]`) or `header:Name`.
Right-click a value of a JSON response → **Save as variable…**. The value goes
to the active environment: the local state, or the keyring if the variable is
secret.

### History and compare

The last 20 responses of each endpoint (body cut at 1 MB, without
`Authorization`, `Proxy-Authorization`, `Cookie` and `Set-Cookie`, secrets
written as `{{name}}`). Check two and press **Compare** to see their diff.

## cURL, Postman and OpenAPI

- **Copy as cURL** (window menu) keeps secrets as `{{name}}`; **with secrets**
  includes them and warns.
- Paste a `curl …` command (bash or cmd quoting) into the URL bar, or use
  **Import cURL from clipboard…**. A Bearer token or `-u` password goes to the
  keyring. `--json`, `--form-string` and joined options such as `-sSL` work
  too; what xlr8 does not use is listed as ignored.
- **Import…** reads Postman v2.1 collections and OpenAPI 3.0/3.1 (JSON or
  YAML). Scripts and tests are dropped with a warning; only internal `$ref`s
  are followed.

## Network

HTTP/1.1 over rustls, verifying with the bundled roots plus the system's
certificates (`api.use_system_certs`), so company and `mkcert` authorities
work. Proxies: `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY`, or a
manual proxy per project (**Environments…** › **Project**), which wins. PAC
files and the system proxy settings are not read.

Limits and defaults are in the [`api` block](configuration.md#api-client) of
`config.json` (Settings › **API**).

## Not included

WebSocket, SSE, GraphQL, gRPC, scripts and test runners, cloud sync, a cookie
jar, HTTP/2 and 3, SOCKS, client certificates, OAuth 2.0/Digest/SigV4/NTLM and
exporting to Postman or OpenAPI.
