import assert from "node:assert/strict"
import { test } from "node:test"
import { neighbor, swipeStep } from "./gestures.ts"

test("only a clear horizontal movement is a swipe", () => {
  assert.equal(swipeStep(-80, 10), 1)
  assert.equal(swipeStep(80, -10), -1)
  assert.equal(swipeStep(30, 0), 0)
  assert.equal(swipeStep(80, 60), 0)
})

test("terminals are walked in the list's order, without wrapping", () => {
  assert.equal(neighbor([4, 7, 2], 7, 1), 2)
  assert.equal(neighbor([4, 7, 2], 7, -1), 4)
  assert.equal(neighbor([4, 7, 2], 2, 1), null)
  assert.equal(neighbor([4, 7, 2], 4, -1), null)
  assert.equal(neighbor([4, 7, 2], null, 1), null)
  assert.equal(neighbor([4, 7, 2], 9, 1), null)
})
