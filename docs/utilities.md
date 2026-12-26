# Utilities

Small text transforms in the command palette (SPEC 35, `v1.11.0`). Everything
runs on your machine: nothing is sent anywhere, saved or written to the log.

Open the palette (`Ctrl+Shift+P`, `Cmd+Shift+P` on macOS) and pick one under
**Utility**. The input is the selection of the focused window, or else the
clipboard, and you can edit it. They need the **Text Utilities**
[extension](extensions.md).

| Utility | Result |
| ------- | ------ |
| Decode JWT | Header and payload as JSON; `iat`, `nbf` and `exp` as dates and whether it expired. **The signature is not verified** |
| Base64 Encode / Decode | Standard and URL-safe, with or without padding. A result that is not text shows in hexadecimal (first 256 bytes) with its size |
| URL Encode / Decode | Encoding of a URL component |
| Convert Timestamp | An epoch in s, ms, µs or ns, or an ISO 8601 date: UTC, local time and epoch. Empty input: now |
| Generate UUID | UUID v4, with **New** |
| Hash Text | MD5, SHA-1, SHA-256, SHA-384 and SHA-512 |
| Format JSON | Indented or minified. Only spaces change: key order and large numbers stay. Errors say line and column |
| Test Regex | Pattern with the `i`, `m` and `s` options, matches highlighted and their groups |

`Ctrl+Enter` (`Cmd+Enter`) copies the result; with several values each row has
its own button. **Replace Selection** shows when the input came from a selection
you can edit, and is one `Ctrl+Z` step.

Inputs are limited to 1 MB and **Test Regex** to 1,000 matches. It uses the Rust
[`regex`](https://docs.rs/regex) syntax, the same as the
[project search](search.md): no lookaround and no backreferences. MD5 and SHA-1
are for comparing, not for security.
