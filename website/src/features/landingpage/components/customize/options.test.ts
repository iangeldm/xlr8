import assert from "node:assert/strict"
import { readFileSync, readdirSync } from "node:fs"
import { test } from "node:test"
import { COLORS, DEFAULTS, GROUPS, buildConfig } from "./options.ts"
import { type Theme, mix, resolveColors } from "./theme.ts"

interface Schema {
  $ref?: string
  allOf?: Schema[]
  anyOf?: Schema[]
  oneOf?: Schema[]
  properties?: Record<string, Schema>
  items?: Schema
  enum?: unknown[]
  default?: unknown
  minimum?: number
  maximum?: number
  definitions?: Record<string, Schema>
}

const root = new URL("../../../../../../", import.meta.url)
const read = (path: string) =>
  JSON.parse(readFileSync(new URL(path, root), "utf8"))
const schema: Schema = read("schemas/config.schema.json")

/** Follows the references: what a key says is above what it points to. */
function flat(node: Schema): Schema {
  const next = node.$ref
    ? schema.definitions?.[node.$ref.split("/").at(-1) ?? ""]
    : node.allOf?.[0]
  if (!next) return node
  const { $ref: _ref, allOf: _all, ...own } = node
  return { ...flat(next), ...own }
}

function find(path: string): Schema {
  let at = flat(schema)
  for (const key of path.split(".")) {
    const next = at.properties?.[key]
    assert.ok(next, `config.json has no ${path}`)
    at = flat(next)
  }
  return at
}

const options = GROUPS.flatMap((group) => group.options)

test("every option is a key of config.json with its default and range", () => {
  for (const option of options) {
    const node = find(option.key)
    assert.deepEqual(option.value, node.default, `${option.key}: default`)
    if (option.kind === "range" || option.kind === "auto-range") {
      assert.equal(option.min, node.minimum, `${option.key}: minimum`)
      assert.equal(option.max, node.maximum, `${option.key}: maximum`)
    }
    if (option.kind === "choice") {
      const values = node.enum ?? node.oneOf?.flatMap((one) => one.enum ?? [])
      assert.deepEqual(
        Object.keys(option.choices).sort(),
        [...(values ?? [])].sort(),
        `${option.key}: choices`
      )
    }
    if (option.kind === "items") {
      const values = flat(node.items ?? {})
      const names =
        values.enum ?? values.oneOf?.flatMap((one) => one.enum ?? [])
      for (const item of Object.keys(option.choices)) {
        assert.ok(names?.includes(item), `${option.key}: ${item}`)
      }
    }
  }
})

test("every color is a key of both variants", () => {
  for (const { key } of COLORS) {
    find(`appearance.dark.${key}`)
    find(`appearance.light.${key}`)
  }
})

test("config.json has only what changes", () => {
  assert.deepEqual(buildConfig("Nord", DEFAULTS), {
    $schema: "./config.schema.json",
    version: 1,
    theme: "Nord"
  })
  assert.deepEqual(
    buildConfig("xlr8 Dark", {
      ...DEFAULTS,
      "font.size": 15,
      "layout.mosaic.gap": 0,
      "layout.status_bar.visible": false,
      "appearance.dark.accent": "#bc8cff",
      "appearance.dark.stage": null
    }),
    {
      $schema: "./config.schema.json",
      version: 1,
      theme: "xlr8 Dark",
      font: { size: 15 },
      layout: { mosaic: { gap: 0 }, status_bar: { visible: false } },
      appearance: { dark: { accent: "#bc8cff" } }
    }
  )
})

test("themes.json has the bundled themes as they are", () => {
  const copy: Theme[] = read("website/src/config/themes.json")
  const files = readdirSync(new URL("assets/themes/", root)).filter((file) =>
    file.endsWith(".json")
  )
  assert.equal(copy.length, files.length)
  for (const file of files) {
    const {
      $schema: _schema,
      version: _version,
      author: _author,
      ...theme
    } = read(`assets/themes/${file}`)
    assert.deepEqual(
      copy.find((one) => one.name === theme.name),
      theme,
      `${file}: run node scripts/themes-web.mjs`
    )
  }
})

test("colors resolve like in the app", () => {
  assert.equal(mix("#000000", "#ffffff", 0.5), "#808080")
  const nord: Theme = read("assets/themes/nord.json")
  const plain = resolveColors(nord, {})
  assert.equal(plain.chrome, nord.ui.surface)
  assert.equal(plain.fill, mix(nord.ui.surface, nord.foreground, 0.08))

  const own = resolveColors(nord, {
    "appearance.dark.surface": "#101010",
    "appearance.dark.text": "#eeeeee",
    "appearance.light.accent": "#ff0000"
  })
  assert.equal(own.chrome, "#101010")
  assert.equal(own.fill, mix("#101010", "#eeeeee", 0.08))
  assert.equal(own.terminalText, "#eeeeee")
  assert.equal(own.accent, nord.ui.accent, "the other variant does not count")
})
