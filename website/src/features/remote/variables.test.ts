import assert from "node:assert/strict"
import { test } from "node:test"
import { fill, usesEnv, variables } from "./variables.ts"

test("each variable is asked once and filled everywhere", () => {
  const command = "scp {{file}} {{ host }}:{{file}}"
  assert.deepEqual(variables(command), ["file", "host"])
  assert.equal(fill(command, { file: "a", host: "pc" }), "scp a pc:a")
  assert.equal(usesEnv(command), false)
  assert.equal(usesEnv("curl -H {{env.TOKEN}}"), true)
})
