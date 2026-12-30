import { useEffect, useRef, useState } from "preact/hooks"
import type { Locale } from "@/libs/i18n"
import { formatMeasured } from "./commands"
import type { DemoTokens } from "./tokens"

/*
 * OpenAI's Codex CLI inside an xlr8 session: its full-screen TUI on the
 * terminal grid, drawn with the theme's ANSI colors like the real one.
 */

type Item =
  | { kind: "user"; text: string }
  | { kind: "explored"; lines: Array<[string, string]> }
  | { kind: "ran"; cmd: string; output: string[] }
  | {
      kind: "edited"
      file: string
      add: number
      del: number
      rows: Array<{ n: number; kind: "add" | "del"; text: string }>
    }
  | { kind: "worked"; seconds: number }
  | { kind: "reply"; text: string }
  | { kind: "interrupted" }

function initialItems(es: boolean): Item[] {
  return [
    {
      kind: "user",
      text: es
        ? "Audita el lock de Term durante el snapshot incremental."
        : "Audit the Term lock during incremental snapshots."
    },
    {
      kind: "explored",
      lines: [
        ["Read", "store.rs, snapshot.rs"],
        ["Search", "lock\\(\\) in src/session"]
      ]
    },
    {
      kind: "ran",
      cmd: "cargo test session",
      output: ["running 64 tests", "test result: ok. 64 passed; 0 failed"]
    },
    {
      kind: "edited",
      file: "src/session/store.rs",
      add: 2,
      del: 1,
      rows: [
        {
          n: 118,
          kind: "del",
          text: "let mut buf = Vec::with_capacity(lines);"
        },
        { n: 118, kind: "add", text: "self.scratch.clear();" },
        { n: 119, kind: "add", text: "self.scratch.reserve(lines);" }
      ]
    },
    { kind: "worked", seconds: 41 },
    {
      kind: "reply",
      text: es
        ? "Reutilizo el búfer de src/session/store.rs: el snapshot ya no reserva memoria mientras tiene el lock de Term."
        : "The buffer in src/session/store.rs is now reused: a snapshot no longer allocates while it holds the Term lock."
    }
  ]
}

function script(es: boolean): Item[] {
  return [
    {
      kind: "explored",
      lines: [
        ["Read", "editor/render.rs"],
        ["List", "benches"]
      ]
    },
    {
      kind: "ran",
      cmd: "xlr8 --bench typing",
      output: [
        `editor_mean   ${formatMeasured("typing.key_to_present_editor_ms_mean")}`,
        `editor_p99    ${formatMeasured("typing.key_to_present_editor_ms_p99")}`
      ]
    },
    { kind: "worked", seconds: 12 },
    {
      kind: "reply",
      text: es
        ? "Confirmado en perfil release: la latencia tecla-a-píxel cabe en un frame a 120 Hz."
        : "Confirmed in the release profile: key-to-pixel latency fits in one frame at 120 Hz."
    }
  ]
}

export default function CodexSession({
  locale,
  t,
  cwd,
  onActivity
}: {
  locale: Locale
  t: DemoTokens
  cwd: string
  onActivity?: (running: boolean) => void
}) {
  const es = locale === "es"
  const dim = t.ansi.brightBlack
  const band = t.light ? "#f0f0f0" : "#1f1f1f"
  const [items, setItems] = useState<Item[]>(() => initialItems(es))
  const [input, setInput] = useState("")
  const [running, setRunning] = useState(false)
  const [elapsed, setElapsed] = useState(0)
  const [context, setContext] = useState(91)
  const timers = useRef<number[]>([])
  const scrollRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)

  useEffect(() => () => timers.current.forEach((x) => clearTimeout(x)), [])

  useEffect(() => {
    onActivity?.(running)
    if (!running) return
    const start = Date.now()
    const id = window.setInterval(
      () => setElapsed(Math.floor((Date.now() - start) / 1000)),
      250
    )
    return () => clearInterval(id)
  }, [running])

  useEffect(() => {
    const el = scrollRef.current
    if (el) el.scrollTop = el.scrollHeight
  }, [items, running])

  const interrupt = () => {
    timers.current.forEach((x) => clearTimeout(x))
    timers.current = []
    setRunning(false)
    setItems((prev) => [...prev, { kind: "interrupted" }])
  }

  const submit = () => {
    const text = input.trim()
    if (!text || running) return
    setInput("")
    setItems((prev) => [...prev, { kind: "user", text }])
    setElapsed(0)
    setRunning(true)
    const steps = script(es)
    steps.forEach((step, i) => {
      timers.current.push(
        window.setTimeout(
          () => {
            setItems((prev) => [...prev, step])
            if (i === steps.length - 1) {
              setRunning(false)
              setContext((v) => Math.max(40, v - 4))
            }
          },
          1000 + i * 900
        )
      )
    })
  }

  return (
    <div
      class="flex min-h-0 flex-1 flex-col font-mono text-[12.5px] leading-[1.5]"
      style={{ color: t.terminalFg }}
      onClick={() => inputRef.current?.focus({ preventScroll: true })}
    >
      <div
        ref={scrollRef}
        class="min-h-0 flex-1 overflow-y-auto px-4 pt-3 pb-2 @md:px-5"
      >
        <div
          class="w-full max-w-[460px] rounded-[6px] border px-3 py-2"
          style={{ borderColor: dim }}
        >
          <div>
            <span style={{ color: dim }}>&gt;_ </span>
            <span class="font-semibold">OpenAI Codex</span>{" "}
            <span style={{ color: dim }}>(v0.48.0)</span>
          </div>
          <div class="mt-2 grid grid-cols-[86px_minmax(0,1fr)]">
            <span style={{ color: dim }}>model:</span>
            <span class="truncate">
              gpt-5.3-codex high{" "}
              <span style={{ color: t.ansi.cyan }}>/model</span>
              <span style={{ color: dim }}> to change</span>
            </span>
            <span style={{ color: dim }}>directory:</span>
            <span class="truncate">{cwd}</span>
          </div>
        </div>

        <div
          class="mt-3 space-y-0.5 pl-1"
          style={{ color: dim }}
        >
          <div>
            {es
              ? "Para empezar, describe una tarea o prueba uno de estos comandos:"
              : "To get started, describe a task or try one of these commands:"}
          </div>
          {[
            [
              "/init",
              es
                ? "crea un AGENTS.md con instrucciones"
                : "create an AGENTS.md file with instructions for Codex"
            ],
            [
              "/status",
              es
                ? "muestra la configuración de la sesión"
                : "show current session configuration"
            ],
            [
              "/review",
              es
                ? "revisa los cambios y busca problemas"
                : "review any changes and find issues"
            ]
          ].map(([cmd, desc]) => (
            <div key={cmd}>
              <span style={{ color: t.fg }}>{cmd}</span> - {desc}
            </div>
          ))}
        </div>

        <div class="mt-4 space-y-3">
          {items.map((item, i) => (
            <CodexItem
              key={i}
              item={item}
              t={t}
              dim={dim}
              band={band}
              es={es}
            />
          ))}
          {running && (
            <div class="flex gap-2">
              <span style={{ color: dim }}>•</span>
              <span class="animate-pulse font-semibold">Working</span>
              <span style={{ color: dim }}>
                ({elapsed}s •{" "}
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation()
                    interrupt()
                  }}
                  class="underline-offset-2 hover:underline"
                >
                  esc {es ? "para interrumpir" : "to interrupt"}
                </button>
                )
              </span>
            </div>
          )}
        </div>
      </div>

      {/* Composer: a full-width band with the › prompt, then the footer */}
      <div class="pb-2">
        <div
          class="flex items-center gap-2 px-4 py-2 @md:px-5"
          style={{ background: band }}
        >
          <span
            class="font-semibold select-none"
            style={{ color: t.fg }}
          >
            ›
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
              } else if (e.key === "Escape" && running) {
                interrupt()
              }
            }}
            placeholder={
              es ? "Pide a Codex lo que sea" : "Ask Codex to do anything"
            }
            aria-label={es ? "Prompt de Codex CLI" : "Codex CLI prompt"}
            class="min-w-0 flex-1 bg-transparent outline-none"
            style={{ caretColor: t.fg }}
          />
        </div>
        <div
          class="px-4 pt-1 text-[11.5px] @md:px-5"
          style={{ color: dim }}
        >
          {context}% {es ? "de contexto libre" : "context left"} · ?{" "}
          {es ? "para atajos" : "for shortcuts"}
        </div>
      </div>
    </div>
  )
}

function CodexItem({
  item,
  t,
  dim,
  band,
  es
}: {
  item: Item
  t: DemoTokens
  dim: string
  band: string
  es: boolean
}) {
  switch (item.kind) {
    case "user":
      return (
        <div
          class="-mx-4 flex gap-2 px-4 py-1.5 @md:-mx-5 @md:px-5"
          style={{ background: band }}
        >
          <span
            class="font-semibold"
            style={{ color: dim }}
          >
            ›
          </span>
          <span class="min-w-0 break-words">{item.text}</span>
        </div>
      )
    case "explored":
      return (
        <div>
          <div class="flex gap-2">
            <span style={{ color: dim }}>•</span>
            <span class="font-semibold">Explored</span>
          </div>
          {item.lines.map(([verb, what], i) => (
            <div
              key={i}
              class="pl-2 whitespace-pre"
            >
              <span style={{ color: dim }}>{i === 0 ? "└ " : "  "}</span>
              <span style={{ color: t.ansi.cyan }}>{verb}</span> {what}
            </div>
          ))}
        </div>
      )
    case "ran":
      return (
        <div>
          <div class="flex gap-2">
            <span style={{ color: t.ansi.green }}>•</span>
            <span>
              <span class="font-semibold">Ran</span>{" "}
              <span style={{ color: t.ansi.cyan }}>{item.cmd}</span>
            </span>
          </div>
          {item.output.map((line, i) => (
            <div
              key={i}
              class="pl-2 whitespace-pre"
              style={{ color: dim }}
            >
              {i === 0 ? "└ " : "  "}
              {line}
            </div>
          ))}
        </div>
      )
    case "edited":
      return (
        <div>
          <div class="flex gap-2">
            <span style={{ color: t.ansi.green }}>•</span>
            <span>
              <span class="font-semibold">Edited</span> {item.file} (
              <span style={{ color: t.ansi.green }}>+{item.add}</span>{" "}
              <span style={{ color: t.ansi.red }}>-{item.del}</span>)
            </span>
          </div>
          <div class="overflow-x-auto pl-4">
            {item.rows.map((row, i) => (
              <div
                key={i}
                class="whitespace-pre"
                style={{
                  color: row.kind === "add" ? t.ansi.green : t.ansi.red
                }}
              >
                <span style={{ color: dim }}>{String(row.n).padStart(4)} </span>
                {row.kind === "add" ? "+" : "-"}
                {row.text}
              </div>
            ))}
          </div>
        </div>
      )
    case "worked":
      return (
        <div
          class="flex items-center gap-2"
          style={{ color: dim }}
        >
          <span class="shrink-0">
            ─ {es ? "Trabajó" : "Worked for"} {item.seconds}s
          </span>
          <span
            class="h-px flex-1"
            style={{ background: dim, opacity: 0.6 }}
          />
        </div>
      )
    case "reply":
      return (
        <div class="flex gap-2">
          <span style={{ color: dim }}>•</span>
          <span class="min-w-0 break-words">{item.text}</span>
        </div>
      )
    case "interrupted":
      return (
        <div class="flex gap-2">
          <span style={{ color: t.ansi.red }}>■</span>
          <span style={{ color: t.ansi.red }}>
            {es ? "Conversación interrumpida" : "Conversation interrupted"}
          </span>
        </div>
      )
  }
}
