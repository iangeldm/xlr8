# SQL client

Query SQLite and PostgreSQL databases inside xlr8 (SPEC 37, `v1.13.0`): saved
connections, a schema tree, an editor with SQL highlighting and a results
table. Until it is opened it costs nothing: no connections are read, no
database is opened, no thread is started and nothing redraws.

> **SQL Client** is an [extension](extensions.md): turn it on in **Extensions** first.

## Opening it

- The **SQL** tab of the tools panel.
- The command palette: `SQL: Open Panel`, `SQL: New Query`,
  `SQL: New Connection`, `SQL: Run`, `SQL: Run All` and `SQL: Cancel`.
- **Open in SQL** on a `.db`, `.sqlite` or `.sqlite3` file in Files (or a
  double click): a window on that file, without saving a connection. **Save
  connection** in the window keeps it. With the extension off, the file offers
  **Turn on** and opens in the client once it is on.
- `toggle_sql_panel` (no default shortcut; set one in Settings › Keybindings).

## Connections

**Settings › SQL** lists and edits them. **New connection** in the panel opens
the same form.

| Field | SQLite | PostgreSQL |
| ----- | ------ | ---------- |
| Name | unique | unique |
| Path | an existing file (`~` is your home) | |
| Host, Port | | `localhost`, `5432` |
| Database | | empty: the user's name |
| User | | required |
| SSL mode | | `disable`, `prefer` (default), `require`, `verify-full` |
| Production | read-only until unlocked | read-only until unlocked |
| Remember password | | in the system keyring |

**Test Connection** reports the server's version or the error.

Connections are saved in `<config dir>/xlr8/sql/connections.json`, which never
holds a password ([schema](../schemas/sql-connections.schema.json)). An entry
that is not valid is skipped with a warning; a file that cannot be parsed is
renamed to `connections.json.bad`.

### Passwords

With **Remember password** the password is stored in the system keyring
(service `xlr8-sql`). Without it, or without a usable keyring, xlr8 asks when
it connects and keeps it in memory only while the connection is in use.

### SSL modes

- `disable`: no encryption.
- `prefer`: encrypts if the server offers it, **without checking the
  certificate**.
- `require`: encrypts, **without checking the certificate**, as `libpq` does.
- `verify-full`: encrypts and checks the certificate chain and the host name,
  with the bundled roots and the system's.

`prefer` and `require` do not protect against someone who can intercept the
connection. Use `verify-full` for anything across a network you do not control.

Supported authentication: `trust`, SCRAM-SHA-256, MD5 and a cleartext
password over TLS only. GSSAPI, SSPI and client certificates are not.

## The schema tree

Expanding a connection connects and lists one level; each level is read when
opened, and freed when closed. PostgreSQL shows schemas (`pg_catalog` and
`information_schema` under **System**), then **Tables** and **Views**, then
columns with their type, `not null` and a key icon for the primary key. SQLite
shows tables, views and columns.

Each connection shows the logo of its engine and a dot with its state, that of
the tree and its windows together: green connected, yellow connecting, red
error, gray not connected.

A double click on a table opens a window with
`SELECT * FROM <table> LIMIT 100;`, not run. The row menu copies the quoted
name; a connection's menu has **New query**, **Edit**, **Duplicate**,
**Refresh schema**, **Disconnect** and **Delete**.

## Query windows

Each window lives in the mosaic and has its own connection to the database,
opened at the first run.

| Action | Keys |
| ------ | ---- |
| Run the selection, or the statement at the cursor | `Ctrl+Enter` (`Cmd+Enter`) |
| Run every statement | `Ctrl+Shift+Enter` (`Cmd+Shift+Enter`) |
| Cancel | **Cancel**, or `Esc` in the editor |
| Copy the selected cells as tab-separated values | `Ctrl+C` (`Cmd+C`) |
| Move the selection; extend it | arrows; with `Shift` |

In a query window `Ctrl+Shift+Enter` runs everything instead of maximizing the
window.

- **Results** show the last statement that returns rows. At most
  `sql.max_rows` rows are loaded («more available» says there were more); a
  result over 64 MB stops and a cell over 64 KB is cut.
- `NULL` is grey, a `BLOB` or `bytea` shows as `<blob N bytes>`, and a long
  cell is cut at `sql.max_cell_chars` when painted.
- Column widths follow the first 200 rows; drag a header's edge to resize.
- A query over `sql.query_timeout_secs` is cancelled.
- A PostgreSQL syntax error shows its `SQLSTATE` and marks the position.
- There are no implicit transactions. After your own `BEGIN` the window says
  **Transaction open**, and closing it asks before rolling back.
- If the server closes the connection, the window says so and the next run
  (or **Reconnect**) opens another.

## Production connections

They open read-only, enforced by the database: PostgreSQL sessions start with
`default_transaction_read_only = on` and SQLite files are opened read-only.
**Unlock writes** asks first and lasts until that window closes; the badge
turns into **PROD · WRITES ON**. New windows, reconnections and restored
windows are read-only again.

This guards against accidents. It is not a permission system: a session can
turn PostgreSQL's setting off itself. For that, connect with a role that has
no write privileges.

## Export

**Export** asks for a file (`.csv` or `.json`) and **runs the statement
again** on a connection of its own, writing every row as it arrives, without
the row limit. That connection is always read-only, so exporting never writes
to the database twice. CSV follows RFC 4180 with a header; JSON is an array of
objects with `null` and unquoted numbers; binary values are hexadecimal.
Temporary tables of the window's session do not exist on the export's
connection.

## History

**History** lists the last 1,000 runs of the connection, with their rows and
duration, and filters them as you type. Choosing one inserts it; `Shift`+click
or `Shift+Enter` also runs it. It is kept in
`<data dir>/xlr8/sql/history/<id>.jsonl`, up to `sql.history_limit` entries.
Statements with the word `PASSWORD` are not saved.

## Sessions

`session.json` keeps each query window's connection and text (up to 256 KB),
never its results. Restored windows connect at the first run. An older xlr8
reading that file ignores them.

## Settings

`config.json` → `sql`, also in Settings › SQL:

| Key | Default | Meaning |
| --- | ------- | ------- |
| `max_rows` | `10000` | rows loaded per result |
| `query_timeout_secs` | `30` | `0`: no limit |
| `max_cell_chars` | `500` | characters painted per cell |
| `history_limit` | `1000` | `0`: no history |

## Limits

No other engines, no schema editor or row editing, no autocomplete, no
`COPY`, `LISTEN/NOTIFY` or prepared statements, no SSH tunnel in the form (use
a forwarding of an [SSH profile](ssh.md)), no SQLite extensions or encryption,
and no query windows in Remote.

## Building without it

The client is the `sql` feature, on by default. `cargo build
--no-default-features` leaves it out entirely.
