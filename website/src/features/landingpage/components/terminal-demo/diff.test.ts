import assert from "node:assert/strict"
import { test } from "node:test"
import { applyHunks, countRows, diffRows, hunksOf } from "./diff.ts"

const old = Array.from({ length: 20 }, (_, i) => `line ${i}`)
const edit = (changes: Record<number, string | null>) =>
  old
    .map((line, i) => (i in changes ? changes[i] : line))
    .filter((line) => line !== null)
    .join("\n")
const before = old.join("\n")

test("a file that does not change has no hunks", () => {
  const rows = diffRows(before, before)
  assert.deepEqual(hunksOf(rows), [])
  assert.equal(
    rows.every((r) => r.kind === "ctx"),
    true
  )
})

test("far changes are two hunks and near ones are one", () => {
  assert.equal(hunksOf(diffRows(before, edit({ 2: "a", 15: "b" }))).length, 2)
  assert.equal(hunksOf(diffRows(before, edit({ 2: "a", 9: "b" }))).length, 1)
  assert.equal(hunksOf(diffRows(before, edit({ 2: "a", 10: "b" }))).length, 2)
})

test("each hunk applies and reverts on its own", () => {
  const rows = diffRows(before, edit({ 2: "a", 15: null }))
  assert.deepEqual(countRows(rows), { added: 1, removed: 2 })
  assert.equal(
    applyHunks(rows, (h) => h === 0),
    edit({ 2: "a" })
  )
  assert.equal(
    applyHunks(rows, (h) => h !== 0),
    edit({ 15: null })
  )
  assert.equal(
    applyHunks(rows, () => true),
    edit({ 2: "a", 15: null })
  )
  assert.equal(
    applyHunks(rows, () => false),
    before
  )
})

test("a new file is one hunk, and without it there is no file", () => {
  const rows = diffRows(null, "one\ntwo")
  assert.deepEqual(countRows(rows), { added: 2, removed: 0 })
  assert.equal(hunksOf(rows).length, 1)
  assert.equal(
    applyHunks(rows, () => false),
    null
  )
})
