import assert from "node:assert/strict"
import { test } from "node:test"
import { MAX_FAVORITES, filterFavorites, toggleFavorite } from "./favorites.ts"

test("a favorite is added in front and removed", () => {
  const one = toggleFavorite(["ls"], "cargo test")
  assert.deepEqual(one, ["cargo test", "ls"])
  assert.deepEqual(toggleFavorite(one!, "ls"), ["cargo test"])
})

test("favorites are capped, and removing still works", () => {
  const full = Array.from({ length: MAX_FAVORITES }, (_, i) => `c${i}`)
  assert.equal(toggleFavorite(full, "one more"), null)
  assert.equal(toggleFavorite(full, "c0")?.length, MAX_FAVORITES - 1)
})

test("favorites are filtered by every word", () => {
  const list = ["cargo test", "cargo run", "pnpm test"]
  assert.deepEqual(filterFavorites(list, ""), list)
  assert.deepEqual(filterFavorites(list, "TEST car"), ["cargo test"])
})
