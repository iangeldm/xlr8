import { useState } from "preact/hooks"
import { formatMeasured } from "./commands"
import { BrandLogo, type BrandName, LucideIcon } from "./icons"
import { BarButton } from "./parts"
import { DARK_TOKENS, type DemoTokens, LIGHT_TOKENS, withAlpha } from "./tokens"

/* Window chrome and views shared by the demo: window buttons, top tabs,
   Stats, Settings and the built-in browser. */

const HEATMAP_WEEKS = [
  [0, 1, 2, 1, 3, 2, 0],
  [1, 2, 3, 2, 4, 1, 0],
  [0, 1, 1, 3, 2, 2, 1],
  [2, 3, 4, 2, 3, 1, 0],
  [1, 2, 2, 4, 3, 2, 1],
  [0, 3, 4, 4, 2, 1, 0],
  [1, 2, 3, 3, 4, 3, 1],
  [2, 4, 3, 2, 4, 2, 0],
  [1, 1, 2, 3, 2, 1, 0],
  [2, 3, 4, 4, 3, 2, 1],
  [1, 2, 3, 2, 4, 3, 0],
  [3, 4, 4, 3, 4, 2, 1],
  [2, 3, 2, 4, 3, 1, 0],
  [1, 2, 4, 3, 4, 2, 1]
]

const PAGES: Array<{ path: string; label: string }> = [
  { path: "/", label: "Home" },
  { path: "/docs", label: "Docs" },
  { path: "/dashboard", label: "Dashboard" }
]

/**
 * The macOS window buttons over xlr8's transparent title bar: close,
 * minimize and zoom, 12 px each, their glyphs shown while the group is
 * hovered, in the 78 px the top bar leaves free at its left.
 */
export function TrafficLights({
  es,
  minimized,
  maximized,
  onClose,
  onMinimize,
  onZoom
}: {
  es: boolean
  minimized: boolean
  maximized: boolean
  onClose: () => void
  onMinimize: () => void
  onZoom: () => void
}) {
  const lights: Array<{
    color: string
    border: string
    label: string
    onClick: () => void
    glyph: "close" | "minimize" | "zoom"
  }> = [
    {
      color: "#ff5f57",
      border: "#e0443e",
      label: es ? "Cerrar" : "Close",
      onClick: onClose,
      glyph: "close"
    },
    {
      color: "#febc2e",
      border: "#dea123",
      label: minimized
        ? es
          ? "Restaurar"
          : "Restore"
        : es
          ? "Minimizar"
          : "Minimize",
      onClick: onMinimize,
      glyph: "minimize"
    },
    {
      color: "#28c840",
      border: "#1aab29",
      label: maximized
        ? es
          ? "Salir de pantalla completa"
          : "Exit Full Screen"
        : es
          ? "Pantalla completa"
          : "Enter Full Screen",
      onClick: onZoom,
      glyph: "zoom"
    }
  ]
  // Their centers are 24 px apart, the least for a target of this size.
  return (
    <div class="group/lights flex h-full w-[78px] shrink-0 items-center gap-3 pl-[11px]">
      {lights.map((light) => (
        <button
          key={light.glyph}
          type="button"
          title={light.label}
          aria-label={light.label}
          onClick={light.onClick}
          class="flex h-3 w-3 items-center justify-center rounded-full border-[0.5px]"
          style={{ background: light.color, borderColor: light.border }}
        >
          <svg
            width="8"
            height="8"
            viewBox="0 0 8 8"
            aria-hidden="true"
            class="opacity-0 transition-opacity duration-[90ms] group-hover/lights:opacity-100"
            fill="none"
            stroke="rgba(0,0,0,0.6)"
            stroke-width="1.1"
            stroke-linecap="round"
          >
            {light.glyph === "close" && <path d="M2 2l4 4M6 2 2 6" />}
            {light.glyph === "minimize" && <path d="M1.5 4h5" />}
            {light.glyph === "zoom" && (
              <path
                d="M2 5.6V2h3.6zM6 2.4V6H2.4z"
                fill="rgba(0,0,0,0.6)"
                stroke="none"
              />
            )}
          </svg>
        </button>
      ))}
    </div>
  )
}

export function TabItem({
  t,
  title,
  brand,
  active,
  dot,
  onSelect,
  onClose,
  es
}: {
  t: DemoTokens
  title: string
  brand: BrandName
  active: boolean
  dot: string | null
  onSelect: () => void
  onClose: () => void
  es: boolean
}) {
  const [hover, setHover] = useState(false)
  return (
    <div
      role="tab"
      aria-selected={active}
      tabIndex={0}
      onClick={onSelect}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault()
          onSelect()
        }
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      title={title}
      class="relative flex h-6 w-[clamp(84px,18vw,164px)] shrink-0 cursor-pointer items-center gap-2 rounded-[6px] px-2 transition-colors duration-[90ms]"
      style={{
        background: active || hover ? t.elevated : "transparent",
        color: active ? t.fg : t.muted
      }}
    >
      <BrandLogo
        brand={brand}
        size={14}
        light={t.light}
        opacity={active ? 1 : 0.7}
      />
      {dot && (
        <span
          class="h-1.5 w-1.5 shrink-0 rounded-full"
          style={{ background: dot }}
        />
      )}
      <span class="min-w-0 flex-1 truncate text-[13px] font-medium">
        {title}
      </span>
      {(active || hover) && (
        <CloseX
          t={t}
          size={16}
          label={es ? `Cerrar ${title}` : `Close ${title}`}
          onClick={onClose}
        />
      )}
    </div>
  )
}

export function CloseX({
  t,
  size,
  label,
  onClick
}: {
  t: DemoTokens
  size: number
  label: string
  onClick: () => void
}) {
  const [hover, setHover] = useState(false)
  return (
    <button
      type="button"
      aria-label={label}
      title="Close Tab"
      onClick={(e) => {
        e.stopPropagation()
        onClick()
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="flex shrink-0 items-center justify-center rounded-[4px]"
      style={{
        width: `${size}px`,
        height: `${size}px`,
        color: hover ? t.accent : t.muted,
        background: hover ? t.border : "transparent"
      }}
    >
      <LucideIcon
        name="close"
        size={12}
      />
    </button>
  )
}

export function StatsView({
  t,
  heat,
  setHeat,
  es
}: {
  t: DemoTokens
  heat: string | null
  setHeat: (v: string) => void
  es: boolean
}) {
  const tiles = [
    { label: es ? "Comandos" : "Commands", value: "4,218" },
    { label: es ? "Éxito" : "Success", value: "96.4%" },
    { label: es ? "Tokens IA" : "AI tokens", value: "1.82M" },
    { label: es ? "Costo est." : "Est. cost", value: "$14.60" }
  ]
  const agents: Array<{
    brand: BrandName
    name: string
    share: number
    color: string
  }> = [
    { brand: "claude", name: "Claude Code", share: 64, color: "#d97757" },
    { brand: "codex", name: "Codex CLI", share: 27, color: "#a3a3a3" },
    { brand: "pnpm", name: "pnpm", share: 9, color: "#f9ad00" }
  ]
  return (
    <div
      class="m-1.5 min-h-0 flex-1 overflow-y-auto rounded-[10px] border px-6 py-5"
      style={{ borderColor: t.border }}
    >
      <h3 class="text-[16px] font-semibold">Stats</h3>
      <p
        class="text-[12px]"
        style={{ color: t.muted }}
      >
        {es
          ? "Datos de ejemplo · leídos de logs locales"
          : "Sample data · read from local logs"}
      </p>
      <div class="mt-4 grid grid-cols-2 gap-3 sm:grid-cols-4">
        {tiles.map((tile) => (
          <div
            key={tile.label}
            class="rounded-[10px] p-3"
            style={{ background: t.elevated }}
          >
            <div class="font-mono text-[18px] leading-6 font-semibold tabular-nums">
              {tile.value}
            </div>
            <div
              class="text-[12px]"
              style={{ color: t.muted }}
            >
              {tile.label}
            </div>
          </div>
        ))}
      </div>

      <div
        class="mt-3 rounded-[10px] p-3"
        style={{ background: t.elevated }}
      >
        <div class="mb-2 text-[13px] font-medium">
          {es ? "Agentes de IA" : "AI agents"}
        </div>
        {agents.map((a) => (
          <div
            key={a.name}
            class="flex items-center gap-2 py-1 text-[12px]"
          >
            <BrandLogo
              brand={a.brand}
              size={14}
              light={t.light}
            />
            <span class="w-24 truncate">{a.name}</span>
            <span
              class="h-1.5 flex-1 overflow-hidden rounded-full"
              style={{ background: t.border }}
            >
              <span
                class="block h-full rounded-full"
                style={{ width: `${a.share}%`, background: a.color }}
              />
            </span>
            <span
              class="w-9 text-right font-mono tabular-nums"
              style={{ color: t.muted }}
            >
              {a.share}%
            </span>
          </div>
        ))}
      </div>

      <div
        class="mt-3 rounded-[10px] p-3"
        style={{ background: t.elevated }}
      >
        <div class="mb-2 flex items-center justify-between text-[13px]">
          <span class="font-medium">{es ? "Actividad" : "Activity"}</span>
          <span
            class="font-mono text-[11px]"
            style={{ color: t.muted }}
          >
            {heat ?? (es ? "Pasa el cursor sobre un día" : "Hover a day")}
          </span>
        </div>
        <div class="flex gap-[3px] overflow-x-auto pb-1">
          {HEATMAP_WEEKS.map((week, wi) => (
            <div
              key={wi}
              class="flex flex-col gap-[3px]"
            >
              {week.map((level, di) => (
                <span
                  key={di}
                  onMouseEnter={() =>
                    setHeat(
                      es
                        ? `Semana ${wi + 1} · día ${di + 1}: ${level * 18} comandos`
                        : `Week ${wi + 1} · day ${di + 1}: ${level * 18} commands`
                    )
                  }
                  class="block h-2.5 w-2.5 rounded-[2px]"
                  style={{
                    background:
                      level === 0
                        ? t.border
                        : withAlpha(t.accent, [0, 0.3, 0.55, 0.8, 1][level])
                  }}
                />
              ))}
            </div>
          ))}
        </div>
      </div>
    </div>
  )
}

export function SettingsView({
  t,
  light,
  setLight,
  es
}: {
  t: DemoTokens
  light: boolean
  setLight: (v: boolean) => void
  es: boolean
}) {
  const themes = [
    { name: "xlr8 Dark", tokens: DARK_TOKENS },
    { name: "xlr8 Light", tokens: LIGHT_TOKENS }
  ]
  return (
    <div
      class="m-1.5 min-h-0 flex-1 overflow-y-auto rounded-[10px] border px-6 py-5"
      style={{ borderColor: t.border }}
    >
      <h3 class="text-[16px] font-semibold">
        {es ? "Apariencia" : "Appearance"}
      </h3>
      <p
        class="text-[12px]"
        style={{ color: t.muted }}
      >
        {es
          ? "Se aplica al instante · config.json con hot-reload"
          : "Applies instantly · config.json hot-reloads"}
      </p>
      <div class="mt-4 grid max-w-[480px] grid-cols-2 gap-3">
        {themes.map(({ name, tokens }) => {
          const selected = tokens.light === light
          return (
            <button
              key={name}
              type="button"
              onClick={() => setLight(tokens.light)}
              aria-pressed={selected}
              class="overflow-hidden rounded-[10px] border text-left"
              style={{
                borderColor: t.border,
                background: selected ? t.elevated : "transparent"
              }}
            >
              <div
                class="h-20 p-3 font-mono text-[11px] leading-4"
                style={{ background: tokens.background, color: tokens.fg }}
              >
                <div style={{ color: tokens.accent }}>~/dev/xlr8</div>
                <div>xlr8 --bench</div>
                <div style={{ color: tokens.success }}>
                  p99 {formatMeasured("throughput.frame_p99_ms")}
                </div>
              </div>
              <div class="flex items-center justify-between px-3 py-2 text-[13px] font-medium">
                {name}
                {selected && (
                  <span style={{ color: t.accent }}>
                    <LucideIcon
                      name="check"
                      size={14}
                    />
                  </span>
                )}
              </div>
            </button>
          )
        })}
      </div>
    </div>
  )
}

export function BrowserPanel({
  t,
  path,
  running,
  mobile,
  canBack,
  canForward,
  onBack,
  onForward,
  onReload,
  onNavigate,
  onToggleMobile,
  onOpenServer,
  es
}: {
  t: DemoTokens
  path: string
  running: boolean
  mobile: boolean
  canBack: boolean
  canForward: boolean
  onBack: () => void
  onForward: () => void
  onReload: () => void
  onNavigate: (path: string) => void
  onToggleMobile: () => void
  onOpenServer: () => void
  es: boolean
}) {
  const page = t.light
    ? {
        bg: "#fafafa",
        fg: "#0a0a0a",
        muted: "#666666",
        card: "#ffffff",
        line: "#eaeaea"
      }
    : {
        bg: "#0a0a0a",
        fg: "#ededed",
        muted: "#a1a1a1",
        card: "#111111",
        line: "#2a2a2a"
      }
  return (
    <section
      aria-label={es ? "Navegador integrado" : "Built-in browser"}
      class="mt-1 flex min-h-0 flex-1 flex-col"
    >
      {/* Toolbar */}
      <div class="flex h-10 shrink-0 items-center gap-0.5 px-1.5">
        <BarButton
          t={t}
          icon="arrow-left"
          iconSize={14}
          label="Back"
          onClick={canBack ? onBack : undefined}
        />
        <BarButton
          t={t}
          icon="arrow-right"
          iconSize={14}
          label="Forward"
          onClick={canForward ? onForward : undefined}
        />
        <BarButton
          t={t}
          icon="rotate-cw"
          iconSize={14}
          label="Reload (F5)"
          onClick={onReload}
        />
        <div
          class="mx-1 flex h-7 min-w-0 flex-1 items-center rounded-[6px] px-2 font-mono text-[12px]"
          style={{ background: t.elevated }}
        >
          <span style={{ color: t.muted }}>localhost:3000</span>
          <span class="truncate">{path === "/" ? "" : path}</span>
        </div>
        <BarButton
          t={t}
          icon={mobile ? "smartphone" : "monitor"}
          iconSize={14}
          label={mobile ? "Mobile · 375 px" : "Responsive"}
          active={mobile}
          onClick={onToggleMobile}
        />
        <BarButton
          t={t}
          icon="external-link"
          iconSize={14}
          label="Open in the system browser"
        />
      </div>

      {/* Strip of local servers */}
      <button
        type="button"
        onClick={onOpenServer}
        class="flex h-7 shrink-0 items-center gap-1.5 px-3 text-left text-[12px]"
        style={{ color: t.muted }}
        title={
          es ? "Ir a la sesión del servidor" : "Go to the server's session"
        }
      >
        <span style={{ color: running ? t.success : t.muted }}>
          <LucideIcon
            name="terminal"
            size={14}
          />
        </span>
        <span class="font-mono">localhost:3000</span>
        <span>· {running ? "pnpm dev" : es ? "detenido" : "stopped"}</span>
      </button>

      {/* Page */}
      <div
        class="flex min-h-0 flex-1 justify-center overflow-hidden"
        style={{ background: t.light ? "#f0f0f0" : "#050505" }}
      >
        <div
          class="flex h-full w-full flex-col overflow-y-auto transition-[max-width] duration-[240ms]"
          style={{
            maxWidth: mobile ? "220px" : "100%",
            background: page.bg,
            color: page.fg
          }}
        >
          {running ? (
            <>
              <div
                class="flex items-center justify-between border-b px-3 py-2"
                style={{ borderColor: page.line }}
              >
                <span class="text-[12px] font-semibold">xlr8-app</span>
                <nav class="flex gap-2 text-[11px]">
                  {PAGES.map((p) => (
                    <button
                      key={p.path}
                      type="button"
                      onClick={() => onNavigate(p.path)}
                      style={{ color: path === p.path ? page.fg : page.muted }}
                      class="hover:underline"
                    >
                      {p.label}
                    </button>
                  ))}
                </nav>
              </div>
              <div class="flex-1 px-4 py-5">
                <div
                  class="text-[11px]"
                  style={{ color: page.muted }}
                >
                  {path === "/" ? "app/page.tsx" : `app${path}/page.tsx`}
                </div>
                <div class="mt-1 text-[18px] leading-6 font-semibold tracking-tight">
                  {path === "/"
                    ? "Ship faster."
                    : path === "/docs"
                      ? "Docs"
                      : "Dashboard"}
                </div>
                <p
                  class="mt-1 text-[11.5px] leading-4"
                  style={{ color: page.muted }}
                >
                  {es
                    ? "Cada clic aquí aparece como una petición GET en la sesión de pnpm dev."
                    : "Every click here shows up as a GET request in the pnpm dev session."}
                </p>
                <div class="mt-4 grid grid-cols-2 gap-2">
                  {["/docs", "/dashboard"].map((p) => (
                    <button
                      key={p}
                      type="button"
                      onClick={() => onNavigate(p)}
                      class="rounded-[8px] border p-2.5 text-left text-[11px] transition-colors"
                      style={{ borderColor: page.line, background: page.card }}
                    >
                      <div class="font-medium">
                        {p === "/docs" ? "Docs →" : "Dashboard →"}
                      </div>
                      <div style={{ color: page.muted }}>{p}</div>
                    </button>
                  ))}
                </div>
              </div>
            </>
          ) : (
            <div class="flex flex-1 flex-col justify-center px-5 py-6">
              <div class="text-[15px] font-semibold">
                {es
                  ? "No se puede acceder a este sitio"
                  : "This site can't be reached"}
              </div>
              <p
                class="mt-1 text-[11.5px] leading-4"
                style={{ color: page.muted }}
              >
                {es
                  ? "localhost rechazó la conexión."
                  : "localhost refused to connect."}
              </p>
              <p
                class="mt-3 font-mono text-[10.5px]"
                style={{ color: page.muted }}
              >
                ERR_CONNECTION_REFUSED
              </p>
            </div>
          )}
        </div>
      </div>
    </section>
  )
}
