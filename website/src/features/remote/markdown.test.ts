import assert from "node:assert/strict"
import { test } from "node:test"
import { blocks, spans } from "./markdown.ts"

test("the blocks of a readme", () => {
  const parsed = blocks(
    "# Title\n\ntext\nmore\n\n- a\n- b\n\n```sh\nls <x>\n```\n> q\n---"
  )
  assert.deepEqual(
    parsed.map((b) => b.kind),
    ["heading", "paragraph", "list", "code", "quote", "rule"]
  )
  assert.deepEqual(parsed[3], { kind: "code", text: "ls <x>" })
})

test("only web links are links", () => {
  assert.equal(spans("[a](https://x.dev)")[0].kind, "link")
  for (const bad of [
    "[a](javascript:alert(1))",
    "![i](https://x.dev/i.png)",
    "[a](./local.md)"
  ])
    assert.equal(spans(bad)[0].kind, "text", bad)
  assert.deepEqual(spans("<img src=x>"), [
    { kind: "text", text: "<img src=x>" }
  ])
})
