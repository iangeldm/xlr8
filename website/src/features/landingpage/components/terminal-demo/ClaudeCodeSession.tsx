import type { ComponentChildren } from "preact"
import { useEffect, useRef, useState } from "preact/hooks"
import type { Locale } from "@/libs/i18n"
import { formatMeasured } from "./commands"

/*
 * Claude Code as it looks inside an xlr8 session: the full-screen TUI on the
 * terminal grid (alternate screen), so xlr8's input editor steps aside and
 * the agent owns every cell. Colors are Claude Code's own truecolor palette.
 */

type PermMode = "default" | "accept" | "plan"

interface DiffRow {
  n: number
  kind: "ctx" | "add" | "del"
  text: string
}

type Item =
  | { kind: "user"; text: string }
  | {
      kind: "tool"
      name: string
      arg: string
      result: string
      diff?: DiffRow[]
    }
  | { kind: "todos"; items: Array<{ text: string; done: boolean }> }
  | { kind: "reply"; text: string }
  | { kind: "interrupted" }
  | { kind: "note"; text: string }
  | { kind: "thinking"; seconds: number }

interface Palette {
  claude: string
  success: string
  error: string
  dim: string
  text: string
  userBg: string
  rule: string
  accept: string
  plan: string
  addBg: string
  delBg: string
}

const DARK: Palette = {
  claude: "#d77757",
  success: "#4eba65",
  error: "#ff6b80",
  dim: "#999999",
  text: "#ffffff",
  userBg: "#373737",
  rule: "#888888",
  accept: "#af87ff",
  plan: "#48968c",
  addBg: "#225c2b",
  delBg: "#7a2936"
}

const LIGHT: Palette = {
  claude: "#d77757",
  success: "#2c7a39",
  error: "#ab2b3f",
  dim: "#666666",
  text: "#000000",
  userBg: "#f0f0f0",
  rule: "#999999",
  accept: "#8700ff",
  plan: "#006666",
  addBg: "#c7f0cf",
  delBg: "#ffd3da"
}

const SPINNER = ["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"]
const VERBS = ["Cogitating", "Pondering", "Schlepping", "Percolating"]

function initialItems(es: boolean): Item[] {
  return [
    {
      kind: "user",
      text: es
        ? "Evita el re-shaping en el atlas de glifos cuando hago scroll rápido."
        : "Avoid re-shaping in the glyph atlas during fast scrolling."
    },
    { kind: "thinking", seconds: 6 },
    {
      kind: "todos",
      items: [
        {
          text: es ? "Medir el shaping por fila" : "Profile per-row shaping",
          done: true
        },
        {
          text: es ? "Cachear filas por hash" : "Cache rows by hash",
          done: true
        },
        {
          text: es ? "Correr tests en release" : "Run release tests",
          done: true
        }
      ]
    },
    {
      kind: "tool",
      name: "Read",
      arg: "src/renderer/atlas.rs",
      result: "Read 142 lines"
    },
    {
      kind: "tool",
      name: "Update",
      arg: "src/renderer/atlas.rs",
      result: "Updated src/renderer/atlas.rs with 2 additions and 1 removal",
      diff: [
        {
          n: 83,
          kind: "ctx",
          text: "pub fn shape_visible_row(&mut self, row: usize) {"
        },
        {
          n: 84,
          kind: "del",
          text: "    let glyphs = self.shaper.shape_row(row, self.size);"
        },
        {
          n: 84,
          kind: "add",
          text: "    let key = self.row_hash(row, self.size);"
        },
        {
          n: 85,
          kind: "add",
          text: "    let glyphs = self.cache.get_or_insert(key, || self.shaper.shape_row(row));"
        }
      ]
    },
    {
      kind: "tool",
      name: "Bash",
      arg: "cargo test --release -p renderer",
      result: "test result: ok. 148 passed; 0 failed; finished in 1.41s"
    },
    {
      kind: "reply",
      text: es
        ? `Listo. GlyphAtlas ahora cachea el shaping por hash de fila: en el benchmark de 100 MB el p99 queda en ${formatMeasured("throughput.frame_p99_ms")} por frame.`
        : `Done. GlyphAtlas now caches shaping by row hash: on the 100 MB benchmark p99 stays at ${formatMeasured("throughput.frame_p99_ms")} per frame.`
    }
  ]
}

/* Scripted answers, picked in turn for each new prompt. */
function scripts(es: boolean): Item[][] {
  return [
    [
      { kind: "thinking", seconds: 3 },
      {
        kind: "tool",
        name: "Search",
        arg: 'pattern: "fn render_tab", path: "src/ui"',
        result: "Found 3 files"
      },
      {
        kind: "tool",
        name: "Read",
        arg: "src/ui/topbar.rs",
        result: "Read 695 lines"
      },
      {
        kind: "tool",
        name: "Update",
        arg: "src/ui/topbar.rs",
        result: "Updated src/ui/topbar.rs with 1 addition and 1 removal",
        diff: [
          {
            n: 312,
            kind: "ctx",
            text: "let tab_h = p.s(TAB_H).min(center.h);"
          },
          { n: 313, kind: "del", text: "let radius = p.s(RADIUS_SM);" },
          { n: 313, kind: "add", text: "let radius = p.s(RADIUS_MD);" }
        ]
      },
      {
        kind: "tool",
        name: "Bash",
        arg: "cargo check",
        result:
          "Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.62s"
      },
      {
        kind: "reply",
        text: es
          ? "Hecho. Las pestañas usan RADIUS_MD como el resto de controles y cargo check pasa limpio."
          : "Done. Tabs now use RADIUS_MD like every other control, and cargo check is clean."
      }
    ],
    [
      { kind: "thinking", seconds: 2 },
      {
        kind: "tool",
        name: "Bash",
        arg: "xlr8 --bench typing",
        result: `editor mean ${formatMeasured("typing.key_to_present_editor_ms_mean")} · p99 ${formatMeasured("typing.key_to_present_editor_ms_p99")}`
      },
      {
        kind: "reply",
        text: es
          ? `La latencia tecla-a-píxel del editor integrado se mantiene dentro de un frame a 120 Hz (p99 ${formatMeasured("typing.key_to_present_editor_ms_p99")}). No hace falta tocar nada.`
          : `Key-to-pixel latency of the built-in editor stays within one frame at 120 Hz (p99 ${formatMeasured("typing.key_to_present_editor_ms_p99")}). Nothing to change.`
      }
    ]
  ]
}

const MODE_LABEL: Record<PermMode, string> = {
  default: "",
  accept: "accept edits on",
  plan: "plan mode on"
}

export default function ClaudeCodeSession({
  locale,
  light,
  cwd,
  onActivity
}: {
  locale: Locale
  light: boolean
  cwd: string
  onActivity?: (running: boolean) => void
}) {
  const es = locale === "es"
  const c = light ? LIGHT : DARK
  const [items, setItems] = useState<Item[]>(() => initialItems(es))
  const [input, setInput] = useState("")
  const [mode, setMode] = useState<PermMode>("accept")
  const [running, setRunning] = useState(false)
  const [frame, setFrame] = useState(0)
  const [elapsed, setElapsed] = useState(0)
  const [tokens, setTokens] = useState(0)
  const timers = useRef<number[]>([])
  const scriptIdx = useRef(0)
  const scrollRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)

  useEffect(() => () => timers.current.forEach((t) => clearTimeout(t)), [])

  useEffect(() => {
    onActivity?.(running)
    if (!running) return
    const start = Date.now()
    const id = window.setInterval(() => {
      setFrame((f) => (f + 1) % SPINNER.length)
      setElapsed(Math.floor((Date.now() - start) / 1000))
      setTokens((t) => t + 37)
    }, 120)
    return () => clearInterval(id)
  }, [running])

  /* Follows new output; the first frame shows the welcome box whole. */
  const mounted = useRef(false)
  useEffect(() => {
    const el = scrollRef.current
    if (el && mounted.current) el.scrollTop = el.scrollHeight
    mounted.current = true
  }, [items, running])

  const stop = () => {
    timers.current.forEach((t) => clearTimeout(t))
    timers.current = []
    setRunning(false)
  }

  const submit = () => {
    const text = input.trim()
    if (!text || running) return
    setInput("")
    if (text === "/clear") {
      setItems([])
      return
    }
    if (text.startsWith("/")) {
      setItems((prev) => [
        ...prev,
        { kind: "user", text },
        {
          kind: "note",
          text: es
            ? `${text}: comando simulado en la demo`
            : `${text}: simulated command in the demo`
        }
      ])
      return
    }
    setItems((prev) => [...prev, { kind: "user", text }])
    setElapsed(0)
    setTokens(0)
    setRunning(true)
    const steps = scripts(es)[scriptIdx.current % 2]
    scriptIdx.current += 1
    steps.forEach((step, i) => {
      const t = window.setTimeout(
        () => {
          setItems((prev) => [...prev, step])
          if (i === steps.length - 1) setRunning(false)
        },
        900 + i * 850
      )
      timers.current.push(t)
    })
  }

  const cycleMode = () =>
    setMode((m) =>
      m === "default" ? "accept" : m === "accept" ? "plan" : "default"
    )

  const verb = VERBS[scriptIdx.current % VERBS.length]

  return (
    <div
      class="flex min-h-0 flex-1 flex-col font-mono text-[12.5px] leading-[1.5]"
      style={{ color: c.text }}
      onClick={() => inputRef.current?.focus({ preventScroll: true })}
    >
      <div
        ref={scrollRef}
        class="min-h-0 flex-1 overflow-y-auto px-3 pt-3 pb-2 @md:px-4"
      >
        {/* Startup header: Clawd beside the version, model and folder */}
        <div class="flex items-center gap-3">
          <Clawd color={c.claude} />
          <div class="min-w-0 leading-[1.5]">
            <div class="truncate">
              <span class="font-semibold">Claude Code</span>{" "}
              <span style={{ color: c.dim }}>v2.1.42</span>
            </div>
            <div
              class="truncate"
              style={{ color: c.dim }}
            >
              Opus 5.5 · Claude Max
            </div>
            <div
              class="truncate"
              style={{ color: c.dim }}
            >
              {cwd}
            </div>
          </div>
        </div>

        <div class="mt-4 space-y-3">
          {items.map((item, i) => (
            <ClaudeItem
              key={i}
              item={item}
              c={c}
            />
          ))}

          {running && (
            <div class="flex items-baseline gap-2">
              <span
                class="inline-block w-[1ch] shrink-0"
                style={{ color: c.claude }}
              >
                {SPINNER[frame]}
              </span>
              <span>
                <span style={{ color: c.claude }}>{verb}…</span>{" "}
                <span style={{ color: c.dim }}>
                  (
                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation()
                      stop()
                      setItems((prev) => [...prev, { kind: "interrupted" }])
                    }}
                    class="underline-offset-2 hover:underline"
                  >
                    esc to interrupt
                  </button>{" "}
                  · {elapsed}s · ↓ {(tokens / 1000).toFixed(1)}k tokens)
                </span>
              </span>
            </div>
          )}
        </div>
      </div>

      {/* Prompt between two rules, the mode line under it */}
      <div class="px-3 pb-2 @md:px-4">
        <div
          class="flex items-center gap-2 border-y py-1"
          style={{ borderColor: c.rule }}
        >
          <span
            class="pl-1 select-none"
            style={{ color: c.text }}
          >
            &gt;
          </span>
          <input
            ref={inputRef}
            type="text"
            value={input}
            onInput={(e) =>
              setInput((e.currentTarget as HTMLInputElement).value)
            }
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault()
                submit()
              } else if (e.key === "Tab" && e.shiftKey) {
                e.preventDefault()
                cycleMode()
              } else if (e.key === "Escape" && running) {
                stop()
                setItems((prev) => [...prev, { kind: "interrupted" }])
              }
            }}
            placeholder={
              es
                ? 'Try "ajusta el radio de las pestañas"'
                : 'Try "tighten the tab radius"'
            }
            aria-label={es ? "Prompt de Claude Code" : "Claude Code prompt"}
            class="min-w-0 flex-1 bg-transparent outline-none"
            style={{ caretColor: c.text }}
          />
        </div>
        <div class="flex items-center gap-x-3 truncate pt-1 pl-1 text-[11.5px]">
          <button
            type="button"
            onClick={cycleMode}
            class="truncate text-left transition-opacity hover:opacity-80"
            style={{
              color:
                mode === "accept" ? c.accept : mode === "plan" ? c.plan : c.dim
            }}
          >
            {mode === "default" ? (
              <span>? for shortcuts</span>
            ) : (
              <span>
                {mode === "accept" ? "⏵⏵" : "⏸"} {MODE_LABEL[mode]}{" "}
                <span style={{ color: c.dim }}>(shift+tab to cycle)</span>
              </span>
            )}
          </button>
        </div>
      </div>
    </div>
  )
}

/* The transcript, in Claude Code's own glyphs: `>` for prompts, `●` for
   tool calls and answers, `⎿` for results, `∴` for thinking. */
function ClaudeItem({ item, c }: { item: Item; c: Palette }) {
  const result = (children: ComponentChildren, color?: string) => (
    <div class="flex pl-[2ch]">
      <span
        class="inline-block w-[3ch] shrink-0"
        style={{ color: c.dim }}
      >
        ⎿
      </span>
      <span
        class="min-w-0 break-words"
        style={{ color }}
      >
        {children}
      </span>
    </div>
  )
  const bullet = (color: string, children: ComponentChildren) => (
    <div class="flex">
      <span
        class="inline-block w-[2ch] shrink-0"
        style={{ color }}
      >
        ●
      </span>
      <span class="min-w-0 break-words">{children}</span>
    </div>
  )
  switch (item.kind) {
    case "user":
      return (
        <div
          class="-mx-3 flex px-3 py-0.5 @md:-mx-4 @md:px-4"
          style={{ background: c.userBg }}
        >
          <span
            class="inline-block w-[2ch] shrink-0"
            style={{ color: c.dim }}
          >
            &gt;
          </span>
          <span class="min-w-0 break-words">{item.text}</span>
        </div>
      )
    case "thinking":
      return (
        <div
          class="italic"
          style={{ color: c.dim }}
        >
          ∴ Thought for {item.seconds}s{" "}
          <span class="not-italic">(ctrl+o to show thinking)</span>
        </div>
      )
    case "note":
      return result(item.text, c.dim)
    case "interrupted":
      return result(
        <>
          Interrupted{" "}
          <span style={{ color: c.dim }}>· What should Claude do instead?</span>
        </>,
        c.error
      )
    case "reply":
      return bullet(c.text, item.text)
    case "todos":
      return (
        <div>
          {bullet(c.success, <span class="font-semibold">Update Todos</span>)}
          {item.items.map((todo, i) => (
            <div
              key={i}
              class="flex pl-[2ch]"
            >
              <span
                class="inline-block w-[3ch] shrink-0"
                style={{ color: c.dim }}
              >
                {i === 0 ? "⎿" : ""}
              </span>
              <span
                style={{
                  color: todo.done ? c.dim : c.text,
                  textDecoration: todo.done ? "line-through" : "none"
                }}
              >
                {todo.done ? "☒" : "☐"} {todo.text}
              </span>
            </div>
          ))}
        </div>
      )
    case "tool":
      return (
        <div>
          {bullet(
            c.success,
            <>
              <span class="font-semibold">{item.name}</span>({item.arg})
            </>
          )}
          {result(
            <>
              {item.result}
              {item.name === "Read" && (
                <span style={{ color: c.dim }}> (ctrl+o to expand)</span>
              )}
            </>
          )}
          {item.diff && (
            <div class="ml-[5ch] overflow-x-auto">
              {item.diff.map((row, i) => (
                <div
                  key={i}
                  class="flex w-max min-w-full pr-2 whitespace-pre"
                  style={{
                    background:
                      row.kind === "add"
                        ? c.addBg
                        : row.kind === "del"
                          ? c.delBg
                          : "transparent"
                  }}
                >
                  <span
                    class="inline-block w-[4ch] shrink-0 pr-[1ch] text-right tabular-nums select-none"
                    style={{ color: c.dim }}
                  >
                    {row.n}
                  </span>
                  <span class="inline-block w-[2ch] shrink-0 select-none">
                    {row.kind === "add" ? "+" : row.kind === "del" ? "-" : " "}
                  </span>
                  <span>{row.text}</span>
                </div>
              ))}
            </div>
          )}
        </div>
      )
  }
}

/*
 * Clawd, Claude Code's mascot, drawn from its quadrant block characters
 * (` ▐▛███▜▌` / `▝▜█████▛▘` / `  ▘▘ ▝▝`) as rectangles: a fallback font
 * would give the block glyphs other widths and break the figure.
 */
const CLAWD = [" ▐▛███▜▌ ", "▝▜█████▛▘", "  ▘▘ ▝▝  "]
const QUADRANTS: Record<string, [number, number, number, number]> = {
  " ": [0, 0, 0, 0],
  "█": [1, 1, 1, 1],
  "▐": [0, 1, 0, 1],
  "▌": [1, 0, 1, 0],
  "▛": [1, 1, 1, 0],
  "▜": [1, 1, 0, 1],
  "▝": [0, 1, 0, 0],
  "▘": [1, 0, 0, 0]
}

function Clawd({ color }: { color: string }) {
  const rects: Array<[number, number]> = []
  CLAWD.forEach((row, y) =>
    [...row].forEach((ch, x) => {
      const [tl, tr, bl, br] = QUADRANTS[ch] ?? [0, 0, 0, 0]
      if (tl) rects.push([x * 2, y * 2])
      if (tr) rects.push([x * 2 + 1, y * 2])
      if (bl) rects.push([x * 2, y * 2 + 1])
      if (br) rects.push([x * 2 + 1, y * 2 + 1])
    })
  )
  return (
    <svg
      width="68"
      height="56"
      viewBox="0 0 18 6"
      preserveAspectRatio="none"
      aria-hidden="true"
      class="shrink-0"
      shape-rendering="crispEdges"
    >
      {rects.map(([x, y]) => (
        <rect
          key={`${x}-${y}`}
          x={x}
          y={y}
          width="1.02"
          height="1.02"
          fill={color}
        />
      ))}
    </svg>
  )
}
