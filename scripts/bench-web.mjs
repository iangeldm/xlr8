// Copies the figures the website shows from docs/bench/ to
// website/src/config/benchmarks.json. The copy exists because the website is
// built on its own, without the rest of the repository.
//
//   node scripts/bench-web.mjs           write the copy
//   node scripts/bench-web.mjs --check   fail if it is not up to date
import { readFileSync, readdirSync, writeFileSync } from "node:fs"
import { fileURLToPath } from "node:url"

const bench = new URL("../docs/bench/", import.meta.url)
const target = new URL("../website/src/config/benchmarks.json", import.meta.url)

// What the website shows of xlr8 alone. The whole report has hundreds.
const RELEASE_FIGURES = [
  "typing.key_to_present_editor_ms_mean",
  "typing.key_to_present_editor_ms_p99",
  "throughput.frame_p99_ms",
  "perf.first_frame_ms",
  "perf.idle_rss_bytes",
  "perf.idle_cpu_pct",
  "perf.tab_uncached_ms",
  "files.open_10k_lines_ms",
  "files.scroll_frame_p99_ms",
  "files.tree_first_rows_ms",
  "files.index_50k_ms",
  "files.diff_large_ms",
  "scm.actions.stage_file.settled_p95_ms"
]

// The website compares these six.
const PROGRAMS = [
  "xlr8",
  "windows-terminal",
  "alacritty",
  "wezterm",
  "warp",
  "vscode"
]

const read = (name) => JSON.parse(readFileSync(new URL(name, bench), "utf8"))

const [version] = readdirSync(bench)
  .map((name) => /^compare-v(\d+\.\d+\.\d+)\.json$/.exec(name)?.[1])
  .filter(Boolean)
  .sort((a, b) => b.localeCompare(a, "en", { numeric: true }))
if (!version) fail("docs/bench has no compare-vX.Y.Z.json")

const compare = read(`compare-v${version}.json`)
const absent = PROGRAMS.filter((id) => !compare.apps[id]?.figures)
if (absent.length) fail(`compare-v${version}.json lacks ${absent.join(", ")}`)

const report = read(`v${version}.json`)
const missing = RELEASE_FIGURES.filter((key) => !report.figures[key])
if (missing.length) fail(`v${version}.json lacks ${missing.join(", ")}`)

const text =
  JSON.stringify(
    {
      compare,
      release: {
        version: report.version,
        date: report.date,
        figures: Object.fromEntries(
          RELEASE_FIGURES.map((key) => [key, report.figures[key]])
        )
      }
    },
    null,
    2
  ) + "\n"

if (process.argv.includes("--check")) {
  let current = ""
  try {
    current = readFileSync(target, "utf8").replaceAll("\r\n", "\n")
  } catch {
    // It is missing: the same as out of date.
  }
  if (current !== text) {
    fail(
      "website/src/config/benchmarks.json does not match docs/bench/: run node scripts/bench-web.mjs"
    )
  }
  console.log(`benchmarks.json matches the reports of v${version}`)
} else {
  writeFileSync(target, text)
  console.log(`Wrote ${fileURLToPath(target)} from the reports of v${version}`)
}

function fail(message) {
  console.error(message)
  process.exit(1)
}
