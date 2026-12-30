import type { ComponentChildren } from "preact"
import { iconFor } from "@/libs/file-icons"
import { BrandLogo, FileIcon, LucideIcon } from "../terminal-demo/icons"
import { HighlightedLine } from "../terminal-demo/syntax"
import { withAlpha } from "../terminal-demo/tokens"
import { type Settings, editorSize } from "./options"
import type { Colors } from "./theme"

/*
 * A window of xlr8 drawn with the measures of the app (`src/ui/design.rs`), in
 * real pixels: the interface grows with `ui_scale` and the text of the
 * terminals with `font.size`.
 */

const SESSIONS = [
  { title: "PowerShell", brand: "powershell", branch: "main" },
  { title: "Claude Code", brand: "claude", branch: "feat/themes" },
  { title: "pnpm dev", brand: "pnpm", branch: "main" }
] as const

const CODE = `pub fn apply(theme: &Theme) -> Colors {
    // Only what you changed: the rest is the one of the theme
    let accent = theme.accent.unwrap_or(BLUE);
    if theme.is_dark() {
        return Colors::dark(accent, 0.08);
    }
    Colors::light(accent, 0.04)
}`.split("\n")

/** What the app uses when `font.family` is null. */
const SYSTEM_MONO =
  '"Cascadia Mono", Consolas, Menlo, ui-monospace, "DejaVu Sans Mono", monospace'

interface Props {
  settings: Settings
  colors: Colors
  /** Shows a classic terminal, with its cursor, in place of the editor. */
  classic: boolean
}

export default function Preview({ settings, colors: c, classic }: Props) {
  const num = (key: string) => settings[key] as number
  const on = (key: string) => settings[key] === true

  const scale = num("ui_scale")
  const radius = (base: number) => `${base * num("appearance.corner_radius")}px`
  const uiText = (num("appearance.ui_font_size") ?? 13) / 13
  /** A step of the type scale of the interface. */
  const type = (size: number) => `${size * uiText}px`
  const compact = settings["appearance.density"] === "compact"

  const opacity = num("appearance.opacity")
  const backdrop = opacity < 1 ? settings["appearance.backdrop"] : "none"
  const see = (color: string) => withAlpha(color, opacity)
  // Two layers of the same color would be less transparent than one.
  const stage = c.stage === c.surface ? undefined : see(c.stage)

  const zoom = num("layout.content_zoom")
  const family = settings["font.family"] as string | null
  const font = {
    fontFamily: family
      ? `${JSON.stringify(family)}, ${SYSTEM_MONO}`
      : SYSTEM_MONO,
    fontWeight: num("font.weight"),
    fontSize: `${num("font.size") * zoom}px`,
    lineHeight: num("font.line_height")
  }

  const mode = settings["layout.mode"]
  const sidebar = mode !== "tabs" && on("layout.sidebar_open")
  const tabs = mode === "tabs" || (mode === "both" && !sidebar)
  const headers = on("layout.mosaic.pane_headers")
  const gap = `${num("layout.mosaic.gap") * scale}px`
  const items = settings["layout.status_bar.items"] as string[]

  const frame = (focused: boolean) => ({
    background: stage,
    borderRadius: `calc(${radius(10)} * ${scale})`,
    borderColor:
      focused && on("layout.mosaic.focus_border")
        ? withAlpha(c.muted, 0.55)
        : c.border
  })

  const header = (icon: ComponentChildren, title: string, focused: boolean) => (
    <div
      class="flex h-[30px] shrink-0 items-center gap-2 border-b px-2.5"
      style={{ zoom: scale, borderColor: c.border }}
    >
      {icon}
      <span
        class="truncate"
        style={{
          fontSize: type(13),
          fontWeight: focused ? 600 : 500,
          color: focused ? c.text : c.muted
        }}
      >
        {title}
      </span>
    </div>
  )

  const chip = (icon: "folder" | "git-branch" | "check", label: string) => (
    <span
      class="inline-flex shrink-0 items-center gap-1 px-2 py-0.5"
      style={{
        fontSize: type(12),
        lineHeight: 4 / 3,
        borderRadius: radius(4),
        background: c.chip,
        color: icon === "check" ? c.success : c.chipText
      }}
    >
      <LucideIcon
        name={icon}
        size={13}
      />
      {label}
    </span>
  )

  const bold = { fontWeight: num("font.bold_weight") }
  const output = (
    <div style={{ color: c.terminalText }}>
      <div>
        <span style={{ ...bold, color: c.ansi.green }}>✓</span> 128 modules{" "}
        <span style={{ color: c.ansi.bright_black }}>transformed</span>
      </div>
      <div>
        dist/<span style={{ color: c.ansi.cyan }}>app.js</span>{" "}
        <span style={{ ...bold, color: c.ansi.yellow }}>42 kB</span>
      </div>
    </div>
  )

  const cursor = (
    <span
      key={`${settings["cursor.shape"]}-${settings["cursor.blink"]}`}
      class={`relative inline-block ${on("cursor.blink") ? "motion-safe:animate-[pulse_1.06s_steps(1)_5]" : ""}`}
      style={{
        width: "1ch",
        height: "1em",
        verticalAlign: "-0.15em",
        ...(settings["cursor.shape"] === "block"
          ? { background: c.cursor }
          : settings["cursor.shape"] === "beam"
            ? { borderLeft: `2px solid ${c.cursor}` }
            : { borderBottom: `2px solid ${c.cursor}` })
      }}
    />
  )

  const classicPane = (
    <div
      class="min-h-0 flex-1 overflow-hidden whitespace-pre"
      style={{ ...font, padding: `${num("padding")}px`, color: c.terminalText }}
    >
      <div>
        <span style={{ color: c.ansi.blue }}>~/dev/app</span> $ pnpm build
      </div>
      {output}
      <div>
        <span style={{ color: c.ansi.blue }}>~/dev/app</span> $ {cursor}
      </div>
    </div>
  )

  const blocksPane = (
    <>
      <div
        class="min-h-0 flex-1 overflow-hidden"
        style={{ padding: `${10 * scale}px ${24 * scale}px` }}
      >
        <div
          class="flex items-center justify-between"
          style={{ zoom: scale, color: c.muted, fontSize: type(12) }}
        >
          <span class="flex items-center gap-2 whitespace-nowrap">
            ~/dev/app {chip("git-branch", "main")}
          </span>
          <span class="flex items-center gap-2">
            1.4s
            <span
              class="px-1 py-0.5"
              style={{
                color: c.success,
                background: withAlpha(c.success, 0.14),
                borderRadius: radius(4)
              }}
            >
              <LucideIcon
                name="check"
                size={13}
              />
            </span>
          </span>
        </div>
        <div
          class="mt-1 whitespace-pre"
          style={font}
        >
          <div style={{ color: c.text }}>pnpm build</div>
          {output}
        </div>
      </div>
      <div
        class="shrink-0 border-t"
        style={{
          borderColor: c.border,
          padding: `${12 * scale}px ${20 * scale}px`
        }}
      >
        <div
          class="flex gap-1 overflow-hidden"
          style={{ zoom: scale }}
        >
          {chip("folder", "~/dev/app")}
          {chip("git-branch", "main")}
          {chip("check", "1.4s")}
        </div>
        <div
          class="mt-1 flex items-center whitespace-pre"
          style={{ ...font, color: c.text }}
        >
          git status
          <span
            class="ml-px w-0.5"
            style={{ height: "1.2em", background: c.accent }}
          />
        </div>
      </div>
    </>
  )

  const codeSize = editorSize(settings) * zoom
  const wrap = on("code_editor.word_wrap")
  const editorPane = (
    <div
      class="min-h-0 flex-1 overflow-hidden py-1"
      style={{
        ...font,
        fontSize: `${codeSize}px`,
        lineHeight: num("code_editor.line_height")
      }}
    >
      {CODE.map((line, i) => {
        const indent = line.length - line.trimStart().length
        return (
          <div
            key={i}
            class="flex"
            style={{ background: i === 2 ? c.selected : undefined }}
          >
            <span
              class="w-[4ch] shrink-0 pr-[1ch] text-right"
              style={{ color: i === 2 ? c.text : c.muted }}
            >
              {i + 1}
            </span>
            {Array.from({ length: indent / 4 }, (_, level) => (
              <span
                key={level}
                class="w-[4ch] shrink-0"
                style={{
                  boxShadow: on("code_editor.indent_guides")
                    ? `inset 1px 0 ${c.border}`
                    : undefined
                }}
              />
            ))}
            <span
              class={
                wrap
                  ? "min-w-0 flex-1 break-words whitespace-pre-wrap"
                  : "whitespace-pre"
              }
            >
              <HighlightedLine
                path="theme.rs"
                text={line.trimStart()}
                palette={c.syntax}
                fg={c.text}
              />
            </span>
          </div>
        )
      })}
    </div>
  )

  const shellIcon = (
    <BrandLogo
      brand="powershell"
      size={14}
    />
  )

  const sessions = sidebar && (
    <div
      class="shrink-0 overflow-hidden"
      style={{
        width: `min(45%, ${num("layout.sidebar_width") * scale}px)`,
        order: settings["layout.panels.sessions"] === "right" ? 1 : -1
      }}
    >
      <div
        class="px-1"
        style={{ zoom: scale * num("layout.sessions_zoom") }}
      >
        <div
          class="flex items-center justify-between px-2 pt-2"
          style={{ height: compact ? "32px" : "36px" }}
        >
          <span
            class="font-semibold"
            style={{ fontSize: type(13) }}
          >
            Sessions
          </span>
          <span style={{ color: c.muted }}>
            <LucideIcon
              name="plus"
              size={16}
            />
          </span>
        </div>
        <div
          class="mx-1 mt-2 mb-2 flex items-center gap-1.5 px-2"
          style={{
            height: compact ? "24px" : "28px",
            fontSize: type(13),
            borderRadius: radius(6),
            background: c.fill,
            color: c.muted
          }}
        >
          <LucideIcon
            name="search"
            size={14}
          />
          <span class="truncate">Filter sessions…</span>
        </div>
        {SESSIONS.map(({ title, brand, branch }, i) => (
          <div
            key={title}
            class="mb-0.5 flex h-[52px] items-center gap-2 px-2"
            style={{
              borderRadius: radius(6),
              background: i === 0 ? c.selected : undefined
            }}
          >
            <span class="flex w-7 shrink-0 justify-center">
              <BrandLogo
                brand={brand}
                size={20}
                light={c.light}
              />
            </span>
            <span class="min-w-0">
              <span
                class="block truncate"
                style={{ fontSize: type(13), fontWeight: i === 0 ? 600 : 500 }}
              >
                {title}
              </span>
              <span
                class="flex items-center gap-0.5"
                style={{ fontSize: type(12), color: c.muted }}
              >
                <LucideIcon
                  name="git-branch"
                  size={13}
                />
                <span class="truncate">{branch}</span>
              </span>
            </span>
          </div>
        ))}
      </div>
    </div>
  )

  const status = on("layout.status_bar.visible") && (
    <div
      class="flex shrink-0 items-center gap-4 overflow-hidden px-3 whitespace-nowrap"
      style={{
        zoom: scale,
        height: compact ? "24px" : "28px",
        fontSize: type(12),
        color: c.muted
      }}
    >
      {items.includes("profile") && (
        <span
          class="flex items-center gap-1 font-medium"
          style={{ color: c.text }}
        >
          {shellIcon} PowerShell
        </span>
      )}
      {items.includes("cwd") && (
        <span class="flex items-center gap-1">
          <LucideIcon
            name="folder"
            size={14}
          />
          ~/dev/app
        </span>
      )}
      <span class="flex-1" />
      {on("ui.show_app_usage") && (
        <span class="tabular-nums">CPU 0.3% · GPU 0.0% · 128 MB</span>
      )}
      {items.includes("branch") && (
        <span
          class="flex items-center gap-1 font-medium"
          style={{ color: c.text }}
        >
          <LucideIcon
            name="git-branch"
            size={14}
          />
          main
        </span>
      )}
    </div>
  )

  return (
    <div
      class="relative h-[440px] overflow-hidden rounded-[10px] border lg:h-[560px]"
      style={{ borderColor: c.border }}
    >
      {/* The desktop behind a translucent window */}
      {opacity < 1 && (
        <div
          class="absolute inset-0"
          style={{
            background:
              "radial-gradient(circle at 22% 24%, #ffb86b 0 11%, transparent 11.5%), radial-gradient(circle at 78% 68%, #61a4ff 0 20%, transparent 20.5%), linear-gradient(145deg, #3b1d6e, #c2477f 55%, #f69220)"
          }}
        />
      )}
      <div
        class="relative flex h-full flex-col"
        style={{
          background: see(c.chrome),
          color: c.text,
          fontFamily: "system-ui, sans-serif",
          backdropFilter:
            backdrop === "blur"
              ? "blur(20px)"
              : backdrop === "mica"
                ? "blur(90px) saturate(0.6)"
                : undefined
        }}
      >
        <div
          class="flex shrink-0 items-center gap-2 overflow-hidden px-3"
          style={{
            zoom: scale,
            height: compact ? "36px" : "40px",
            fontSize: type(14)
          }}
        >
          <span class="mr-1 flex gap-2">
            <span class="h-3 w-3 rounded-full bg-[#ff5f57]" />
            <span class="h-3 w-3 rounded-full bg-[#febc2e]" />
            <span class="h-3 w-3 rounded-full bg-[#28c840]" />
          </span>
          <span class="font-semibold">xlr8</span>
          {tabs ? (
            SESSIONS.map(({ title, brand }, i) => (
              <span
                key={title}
                class="flex h-6 w-[130px] min-w-0 items-center gap-2 px-2 font-medium"
                style={{
                  fontSize: type(13),
                  borderRadius: radius(6),
                  background: i === 0 ? c.selected : undefined,
                  color: i === 0 ? c.text : c.muted
                }}
              >
                <BrandLogo
                  brand={brand}
                  size={14}
                  light={c.light}
                />
                <span class="truncate">{title}</span>
              </span>
            ))
          ) : (
            <>
              <span style={{ color: c.muted }}>/</span>
              <span class="truncate">PowerShell</span>
            </>
          )}
        </div>

        <div class="flex min-h-0 flex-1">
          {sessions}
          <div class="flex min-w-0 flex-1 flex-col">
            <div
              class="flex min-h-0 flex-1 flex-col"
              style={{ gap, padding: gap }}
            >
              <div
                class="flex min-h-0 flex-[1.15] flex-col overflow-hidden border"
                style={frame(true)}
              >
                {headers && header(shellIcon, "PowerShell", true)}
                {on("blocks.enabled") ? blocksPane : classicPane}
              </div>
              <div
                class="flex min-h-0 flex-1 flex-col overflow-hidden border"
                style={frame(false)}
              >
                {classic
                  ? headers &&
                    header(
                      <LucideIcon
                        name="terminal"
                        size={14}
                      />,
                      "ssh server",
                      false
                    )
                  : header(
                      <FileIcon
                        src={iconFor("theme.rs", false, false, c.light)}
                        size={14}
                      />,
                      "theme.rs",
                      false
                    )}
                {classic ? classicPane : editorPane}
              </div>
            </div>
            {status}
          </div>
        </div>
      </div>
    </div>
  )
}
