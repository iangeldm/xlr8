import assert from "node:assert/strict"
import { test } from "node:test"
import { hiddenLines, holdsValues } from "./env.ts"

test("only files with real values are hidden", () => {
  for (const name of [".env", ".env.local", "prod.env", ".envrc", ".dev.vars"])
    assert.equal(holdsValues(name), true, name)
  for (const name of [".env.example", ".env.sample", "env.ts", "README.md"])
    assert.equal(holdsValues(name), false, name)
})

test("every value hides, names and comments stay", () => {
  const dots = "••••••••"
  assert.deepEqual(
    hiddenLines([
      "# Keys",
      "TOKEN=abc",
      "# OLD=abc",
      "EMPTY=",
      "",
      'CERT="one',
      "two=2",
      'three"',
      "PORT=1"
    ]),
    [
      "# Keys",
      `TOKEN=${dots}`,
      `# OLD=${dots}`,
      "EMPTY=",
      "",
      `CERT=${dots}`,
      dots,
      dots,
      `PORT=${dots}`
    ]
  )
})
