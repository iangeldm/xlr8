import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { test } from "node:test"
import {
  FRAME_DATA,
  PROTOCOL,
  negotiate,
  parseOutputFrame,
  parsePairLink,
  parseServerMessage
} from "./protocol.ts"

const fixtures = (name: string): { t: string }[] =>
  JSON.parse(
    readFileSync(
      new URL(
        `../../../../tests/fixtures/remote/${name}.json`,
        import.meta.url
      ),
      "utf8"
    )
  )

test("every server fixture parses", () => {
  for (const message of fixtures("server")) {
    assert.deepEqual(parseServerMessage(JSON.stringify(message)), message)
  }
})

test("client fixtures cover every message the app sends", () => {
  assert.deepEqual(
    fixtures("client").map((m) => m.t),
    [
      "pair",
      "auth",
      "unlock",
      "lock_set",
      "open",
      "leave",
      "key",
      "run",
      "paste",
      "fit",
      "unfit",
      "new",
      "close",
      "history",
      "blocks",
      "output",
      "scroll",
      "list",
      "read",
      "changes",
      "diff",
      "log",
      "commit",
      "project",
      "ports",
      "share",
      "unshare",
      "kill"
    ]
  )
})

test("computers on 1 to 3 are spoken to in their version", () => {
  assert.equal(negotiate(1), 1)
  assert.equal(negotiate(PROTOCOL), 3)
  assert.equal(negotiate(PROTOCOL + 1), null)
  assert.equal(negotiate(0), null)
})

test("unknown messages are refused", () => {
  for (const bad of ["", "[]", '{"t":"nope"}', '{"t":"size","tab":"1"}']) {
    assert.equal(parseServerMessage(bad), null, bad)
  }
})

test("output frames", () => {
  const frame = parseOutputFrame(
    new Uint8Array([1, 0, 0, 0, 0, 0, 0, 1, 2, 104, 105]).buffer
  )
  assert.equal(frame?.kind, FRAME_DATA)
  assert.equal(frame?.tab, 258)
  assert.deepEqual([...(frame?.content ?? [])], [104, 105])
})

test("pairing links", () => {
  assert.deepEqual(
    parsePairLink(
      "https://xlr8-terminal-website.vercel.app/remote#pair=pc.tail.ts.net:8443/ABCDE12345"
    ),
    { host: "pc.tail.ts.net:8443", code: "ABCDE12345" }
  )
  assert.equal(parsePairLink("https://example.com/#pair=nope"), null)
})
