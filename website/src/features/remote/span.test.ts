import assert from "node:assert/strict"
import { test } from "node:test"
import { span, wordAt } from "./span.ts"

test("a selection is read forwards whichever end moves", () => {
  const a = { col: 8, row: 2 }
  const b = { col: 3, row: 4 }
  assert.deepEqual(span(a, b, 80), { col: 8, row: 2, length: 156 })
  assert.deepEqual(span(b, a, 80), span(a, b, 80))
  assert.deepEqual(span(a, a, 80), { col: 8, row: 2, length: 1 })
})

test("a long press takes the word under it", () => {
  assert.deepEqual(wordAt("cargo test --all", 7), [6, 9])
  assert.deepEqual(wordAt("cargo test", 5), [5, 5])
  assert.deepEqual(wordAt("ls", 9), [9, 9])
})
