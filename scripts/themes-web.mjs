// Copies the bundled themes to website/src/config/themes.json, for the
// playground of the landing page. The copy exists because the website is built
// on its own, without the rest of the repository.
//
//   node scripts/themes-web.mjs           write the copy
//   node scripts/themes-web.mjs --check   fail if it is not up to date
import { readFileSync, readdirSync, writeFileSync } from "node:fs"
import { fileURLToPath } from "node:url"

const source = new URL("../assets/themes/", import.meta.url)
const target = new URL("../website/src/config/themes.json", import.meta.url)

// The order of the gallery: the themes of xlr8 first.
const FIRST = ["xlr8 Dark", "xlr8 Light", "xlr8 Mono", "xlr8 Mono Light"]
const rank = ({ name }) => (FIRST.indexOf(name) + 1 || FIRST.length + 1)

const themes = readdirSync(source)
  .filter((file) => file.endsWith(".json"))
  .map((file) => {
    const { $schema, version, author, ...theme } = JSON.parse(
      readFileSync(new URL(file, source), "utf8")
    )
    return theme
  })
  .sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name, "en"))

const text = JSON.stringify(themes, null, 2) + "\n"

if (process.argv.includes("--check")) {
  let current = ""
  try {
    current = readFileSync(target, "utf8").replaceAll("\r\n", "\n")
  } catch {
    // It is missing: the same as out of date.
  }
  if (current !== text) {
    console.error(
      "website/src/config/themes.json does not match assets/themes/: run node scripts/themes-web.mjs"
    )
    process.exit(1)
  }
  console.log(`themes.json matches the ${themes.length} bundled themes`)
} else {
  writeFileSync(target, text)
  console.log(`Wrote ${fileURLToPath(target)}`)
}
