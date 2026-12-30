import { useEffect, useMemo, useRef, useState } from "preact/hooks"
import { copyToClipboard } from "@/libs/clipboard"
import type { Locale } from "@/libs/i18n"
import {
  type CommandBlock,
  DEMO_COMMANDS,
  type GitState,
  KNOWN_PROGRAMS,
  type Line,
  type ShellAction,
  type Tone,
  newId,
  requestLines,
  runCommand,
  serverBootLines
} from "./commands"
import { type IconName, LucideIcon } from "./icons"
import { Badge, Chip } from "./parts"
import { type DemoTokens, formatDuration, nowHHMM, withAlpha } from "./tokens"

/*
 * A shell session in xlr8: command blocks over the terminal background and
 * the built-in input editor docked at the bottom. While a command runs
 * without the alternate screen (`pnpm dev`), the editor gives way to the
 * `Direct input` strip.
 */

/** Something another part of the window asks of a terminal. */
export interface RunRequest {
  id: string
  /** `null` stops what runs. */
  command: string | null
}

export interface BrowserHit {
  id: number
  path: string
}

export default function ShellSession({
  locale,
  t,
  cwd,
  git,
  initialBlocks,
  bootServer = false,
  browserHit,
  request,
  onRequestTaken,
  onAction,
  onServer
}: {
  locale: Locale
  t: DemoTokens
  cwd: string
  git: GitState
  initialBlocks: CommandBlock[]
  bootServer?: boolean
  browserHit: BrowserHit | null
  request: RunRequest | null
  onRequestTaken: () => void
  /** Navigation the window handles (views, panels, other sessions). */
  onAction: (action: ShellAction) => void
  onServer?: (running: boolean) => void
}) {
  const es = locale === "es"
  const { branch } = git
  const [blocks, setBlocks] = useState<CommandBlock[]>(() => {
    if (!bootServer) return initialBlocks
    const startedAt = Date.now() - 192_000
    return [
      ...initialBlocks,
      {
        id: newId("srv"),
        command: "pnpm dev",
        cwd,
        branch,
        time: nowHHMM(),
        startedAt,
        durationMs: 0,
        exitCode: null,
        server: true,
        lines: [
          ...serverBootLines(cwd),
          ...requestLines("/", true),
          ...requestLines("/api/metrics", false)
        ]
      }
    ]
  })
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({})
  const [selected, setSelected] = useState<string | null>(null)
  const [hovered, setHovered] = useState<string | null>(null)
  const [copied, setCopied] = useState<string | null>(null)
  const [input, setInput] = useState("")
  const [history, setHistory] = useState<string[]>(() =>
    initialBlocks.map((b) => b.command).reverse()
  )
  const [historyIdx, setHistoryIdx] = useState(-1)
  const [now, setNow] = useState(() => Date.now())
  const visited = useRef(new Set<string>(["/", "/api/metrics"]))
  const scrollRef = useRef<HTMLDivElement>(null)
  const editorRef = useRef<HTMLTextAreaElement>(null)

  const running = blocks.find((b) => b.exitCode === null) ?? null
  const last = [...blocks].reverse().find((b) => b.exitCode !== null) ?? null

  useEffect(() => {
    onServer?.(Boolean(running?.server))
  }, [running?.id])

  /* Live duration of the running block. */
  useEffect(() => {
    if (!running) return
    const id = window.setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(id)
  }, [running?.id])

  /* The built-in browser's requests reach the dev server's log. */
  useEffect(() => {
    if (!browserHit || !running?.server) return
    const first = !visited.current.has(browserHit.path)
    visited.current.add(browserHit.path)
    setBlocks((prev) =>
      prev.map((b) =>
        b.id === running.id
          ? {
              ...b,
              lines: [...b.lines, ...requestLines(browserHit.path, first)]
            }
          : b
      )
    )
  }, [browserHit?.id])

  useEffect(() => {
    const el = scrollRef.current
    if (el) el.scrollTop = el.scrollHeight
  }, [blocks.length, running?.lines.length])

  const ghost = useMemo(() => {
    const typed = input.trimStart()
    if (!typed || typed.includes("\n")) return ""
    const match = DEMO_COMMANDS.find(
      (c) => c.startsWith(typed.toLowerCase()) && c.length > typed.length
    )
    return match ? match.slice(typed.length) : ""
  }, [input])

  const stop = () => {
    if (!running) return
    setBlocks((prev) =>
      prev.map((b) =>
        b.id === running.id
          ? {
              ...b,
              exitCode: 130,
              durationMs: Date.now() - b.startedAt,
              lines: [...b.lines, [{ text: "^C", tone: "dim" }]]
            }
          : b
      )
    )
  }

  const interrupt = () => {
    stop()
    window.setTimeout(
      () => editorRef.current?.focus({ preventScroll: true }),
      0
    )
  }

  const execute = (raw: string) => {
    const cmd = raw.trim()
    if (!cmd || running) return
    setHistory((prev) => [cmd, ...prev.filter((h) => h !== cmd)].slice(0, 30))
    setHistoryIdx(-1)
    setInput("")
    const action = runCommand(cmd, locale, git)
    const base = {
      id: newId("blk"),
      command: cmd,
      cwd,
      branch,
      time: nowHHMM(),
      startedAt: Date.now()
    }
    if (action.kind === "clear") {
      setBlocks([])
      return
    }
    if (action.kind === "server") {
      visited.current = new Set(["/"])
      setBlocks((prev) => [
        ...prev,
        {
          ...base,
          durationMs: 0,
          exitCode: null,
          server: true,
          lines: [...serverBootLines(cwd), ...requestLines("/", true)]
        }
      ])
      return
    }
    if (action.kind === "block") {
      setBlocks((prev) => [
        ...prev,
        {
          ...base,
          durationMs: action.durationMs,
          exitCode: action.exitCode,
          lines: action.lines
        }
      ])
      return
    }
    onAction(action)
  }

  useEffect(() => {
    if (!request) return
    if (request.command === null) stop()
    else execute(request.command)
    onRequestTaken()
  }, [request?.id])

  const copy = async (key: string, text: string) => {
    await copyToClipboard(text)
    setCopied(key)
    window.setTimeout(() => setCopied((c) => (c === key ? null : c)), 1300)
  }

  const toneColor = (tone?: Tone) => {
    switch (tone) {
      case "dim":
        return t.ansi.brightBlack
      case "red":
        return t.ansi.red
      case "green":
        return t.ansi.green
      case "yellow":
        return t.ansi.yellow
      case "blue":
        return t.ansi.blue
      case "magenta":
        return t.ansi.magenta
      case "cyan":
        return t.ansi.cyan
      default:
        return t.terminalFg
    }
  }

  const renderLine = (line: Line, i: number) => (
    <div
      key={i}
      class="min-h-[1.45em] whitespace-pre"
    >
      {line.map((seg, j) =>
        seg.link ? (
          <button
            key={j}
            type="button"
            onClick={(e) => {
              e.stopPropagation()
              onAction({ kind: "browser" })
            }}
            class="underline decoration-1 underline-offset-[3px] hover:opacity-80"
            style={{ color: toneColor(seg.tone) }}
            title={
              es
                ? "Abrir en el navegador integrado"
                : "Open in the built-in browser"
            }
          >
            {seg.text}
          </button>
        ) : (
          <span
            key={j}
            style={{
              color: toneColor(seg.tone),
              fontWeight: seg.bold ? 600 : undefined
            }}
          >
            {seg.text}
          </span>
        )
      )}
    </div>
  )

  const firstWord = input.trimStart().split(/\s/)[0] ?? ""
  const leading = input.slice(0, input.length - input.trimStart().length)
  const rest = input.slice(leading.length + firstWord.length)

  return (
    <div
      class="flex min-h-0 flex-1 flex-col outline-none"
      tabIndex={-1}
      onKeyDown={(e) => {
        if (running && e.ctrlKey && e.key.toLowerCase() === "c") {
          e.preventDefault()
          interrupt()
        }
      }}
    >
      <div
        ref={scrollRef}
        class="min-h-0 flex-1 overflow-y-auto py-2"
      >
        {blocks.length === 0 && (
          <div
            class="flex h-full flex-col items-center justify-center gap-2 px-6 text-center"
            style={{ color: t.muted }}
          >
            <LucideIcon
              name="square-terminal"
              size={32}
            />
            <p class="text-[13px]">
              {es ? "Escribe " : "Type "}
              <span
                class="font-mono"
                style={{ color: t.fg }}
              >
                help
              </span>
              {es
                ? " para ver qué puedes probar."
                : " to see what you can try."}
            </p>
          </div>
        )}

        {blocks.map((block, index) => {
          const isCollapsed = collapsed[block.id] ?? false
          const isSelected = selected === block.id
          const failed = block.exitCode !== null && block.exitCode !== 0
          const duration =
            block.exitCode === null ? now - block.startedAt : block.durationMs
          const showActions = hovered === block.id || isSelected
          return (
            <div
              key={block.id}
              class={index > 0 ? "mt-4" : ""}
            >
              <div
                class="group relative px-4 py-2 @md:px-6"
                style={{
                  background: isSelected ? t.elevated : "transparent"
                }}
                onMouseEnter={() => setHovered(block.id)}
                onMouseLeave={() =>
                  setHovered((h) => (h === block.id ? null : h))
                }
                onClick={() =>
                  setSelected((s) => (s === block.id ? null : block.id))
                }
              >
                {/* Header: cwd, branch chip; time, duration, status */}
                <div class="flex h-5 items-center justify-between gap-2 text-[12px]">
                  <div class="flex min-w-0 items-center gap-2">
                    <span
                      class="truncate font-mono"
                      style={{ color: t.muted }}
                    >
                      {block.cwd}
                    </span>
                    <Chip
                      t={t}
                      icon="git-branch"
                      label={block.branch}
                    />
                    {isCollapsed && (
                      <span style={{ color: t.muted }}>
                        {block.lines.length}{" "}
                        {es ? "líneas ocultas" : "lines hidden"}
                      </span>
                    )}
                  </div>
                  <div
                    class="flex shrink-0 items-center gap-2 font-mono tabular-nums"
                    style={{ color: t.muted }}
                  >
                    <span class="hidden @md:inline">{block.time}</span>
                    <span>{formatDuration(duration)}</span>
                    {block.exitCode === null ? (
                      <Badge
                        label="…"
                        color={t.muted}
                      />
                    ) : failed ? (
                      <Badge
                        icon="close"
                        label={String(block.exitCode)}
                        color={t.error}
                      />
                    ) : (
                      <Badge
                        icon="check"
                        color={t.success}
                      />
                    )}
                  </div>
                </div>
                <div
                  class="mt-1 truncate font-mono text-[13.5px] leading-5"
                  style={{ color: t.fg }}
                >
                  {block.command}
                </div>
                {!isCollapsed && block.lines.length > 0 && (
                  <div class="mt-1.5 overflow-x-auto font-mono text-[12.5px] leading-[1.45]">
                    {block.lines.map(renderLine)}
                  </div>
                )}

                {/* Floating actions capsule (level 2) */}
                {showActions && (
                  <div
                    class="absolute top-1.5 right-4 flex items-center gap-0.5 rounded-[6px] p-0.5"
                    style={{ background: isSelected ? t.border : t.elevated }}
                    onClick={(e) => e.stopPropagation()}
                  >
                    {(
                      [
                        [
                          "copy",
                          es ? "Copiar comando" : "Copy command",
                          () => copy(`${block.id}-c`, block.command),
                          `${block.id}-c`
                        ],
                        [
                          "file",
                          es ? "Copiar salida" : "Copy output",
                          () =>
                            copy(
                              `${block.id}-o`,
                              block.lines
                                .map((l) => l.map((s) => s.text).join(""))
                                .join("\n")
                            ),
                          `${block.id}-o`
                        ],
                        [
                          "rotate-ccw",
                          es ? "Volver a ejecutar" : "Rerun",
                          () => execute(block.command),
                          ""
                        ],
                        [
                          isCollapsed ? "chevron-right" : "chevron-down",
                          isCollapsed
                            ? es
                              ? "Expandir"
                              : "Expand"
                            : es
                              ? "Colapsar"
                              : "Collapse",
                          () =>
                            setCollapsed((c) => ({
                              ...c,
                              [block.id]: !isCollapsed
                            })),
                          ""
                        ]
                      ] as Array<[IconName, string, () => void, string]>
                    ).map(([icon, label, fn, key]) => (
                      <ActionButton
                        key={label}
                        t={t}
                        icon={key && copied === key ? "check" : icon}
                        label={label}
                        onClick={fn}
                        success={Boolean(key && copied === key)}
                      />
                    ))}
                  </div>
                )}
              </div>
            </div>
          )
        })}
      </div>

      {running ? (
        /* Direct input strip while a command runs without the alt screen */
        <div
          class="flex h-11 shrink-0 items-center border-t px-2"
          style={{ borderColor: t.border }}
        >
          <span
            class="min-w-0 flex-1 truncate px-3 text-[12px]"
            style={{ color: t.muted }}
          >
            {es
              ? "Entrada directa · Ctrl+C interrumpe"
              : "Direct input · Ctrl+C interrupts"}
          </span>
          <span
            class="mr-3 font-mono text-[12px] tabular-nums"
            style={{ color: t.muted }}
          >
            {formatDuration(now - running.startedAt)}
          </span>
          <StopButton
            t={t}
            label={
              es
                ? "Interrumpir comando (Ctrl+C)"
                : "Interrupt running command (Ctrl+C)"
            }
            onClick={interrupt}
          />
        </div>
      ) : (
        /* Built-in input editor, docked across the full width */
        <div
          class="shrink-0 border-t px-2 py-2"
          style={{ borderColor: t.border }}
          onClick={() => editorRef.current?.focus({ preventScroll: true })}
        >
          <div class="px-3 py-2">
            <div class="flex min-w-0 flex-wrap items-center gap-1">
              <Chip
                t={t}
                icon="square-terminal"
                label={cwd}
              />
              <Chip
                t={t}
                icon="git-branch"
                label={branch}
              />
              {last && (
                <Chip
                  t={t}
                  icon={last.exitCode === 0 ? "check" : "close"}
                  label={
                    last.exitCode === 0
                      ? formatDuration(last.durationMs)
                      : `${last.exitCode} · ${formatDuration(last.durationMs)}`
                  }
                  color={last.exitCode === 0 ? t.success : t.error}
                />
              )}
            </div>
            <div class="relative mt-1 font-mono text-[14px] leading-5">
              <div
                aria-hidden="true"
                class="pointer-events-none absolute inset-0 break-all whitespace-pre-wrap"
              >
                {input ? (
                  <>
                    <span>{leading}</span>
                    <span
                      style={{
                        color: KNOWN_PROGRAMS.has(firstWord.toLowerCase())
                          ? t.success
                          : t.error
                      }}
                    >
                      {firstWord}
                    </span>
                    <span style={{ color: t.fg }}>{rest}</span>
                    <span style={{ color: t.muted }}>{ghost}</span>
                  </>
                ) : (
                  <span style={{ color: t.muted }}>
                    {es ? "Escribe un comando…" : "Type a command…"}
                  </span>
                )}
              </div>
              <textarea
                ref={editorRef}
                rows={1}
                value={input}
                spellcheck={false}
                autocomplete="off"
                onInput={(e) =>
                  setInput((e.currentTarget as HTMLTextAreaElement).value)
                }
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.shiftKey) {
                    e.preventDefault()
                    execute(input)
                  } else if (
                    (e.key === "Tab" || e.key === "ArrowRight") &&
                    ghost
                  ) {
                    const el = e.currentTarget as HTMLTextAreaElement
                    if (e.key === "Tab" || el.selectionStart === input.length) {
                      e.preventDefault()
                      setInput(input + ghost)
                    }
                  } else if (
                    e.key === "ArrowUp" &&
                    !input.includes("\n") &&
                    history.length
                  ) {
                    e.preventDefault()
                    const next = Math.min(historyIdx + 1, history.length - 1)
                    setHistoryIdx(next)
                    setInput(history[next])
                  } else if (e.key === "ArrowDown" && historyIdx >= 0) {
                    e.preventDefault()
                    const next = historyIdx - 1
                    setHistoryIdx(next)
                    setInput(next < 0 ? "" : history[next])
                  }
                }}
                aria-label={
                  es ? "Editor de comandos de xlr8" : "xlr8 command editor"
                }
                class="relative block w-full resize-none overflow-hidden bg-transparent text-transparent outline-none"
                style={{ caretColor: t.fg }}
              />
            </div>
          </div>
        </div>
      )}
    </div>
  )
}

function ActionButton({
  t,
  icon,
  label,
  onClick,
  success
}: {
  t: DemoTokens
  icon: IconName
  label: string
  onClick: () => void
  success: boolean
}) {
  const [hover, setHover] = useState(false)
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={onClick}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="flex h-6 w-6 items-center justify-center rounded-[4px] transition-colors duration-[90ms]"
      style={{
        color: success ? t.success : hover ? t.accent : t.muted,
        background: hover ? t.border : "transparent"
      }}
    >
      <LucideIcon
        name={icon}
        size={14}
      />
    </button>
  )
}

function StopButton({
  t,
  label,
  onClick
}: {
  t: DemoTokens
  label: string
  onClick: () => void
}) {
  const [hover, setHover] = useState(false)
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={onClick}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="flex h-7 w-7 items-center justify-center rounded-full transition-colors duration-[90ms]"
      style={{
        color: t.error,
        background: hover ? withAlpha(t.error, 0.3) : "transparent"
      }}
    >
      <LucideIcon
        name="close"
        size={14}
      />
    </button>
  )
}
