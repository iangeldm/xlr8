import type { ComponentChildren } from "preact"
import { useState } from "preact/hooks"
import { type IconName, LucideIcon } from "./icons"
import { BarButton } from "./parts"
import { type DemoTokens, withAlpha } from "./tokens"
import { type EnvEntry, missingEnv } from "./workspace"

/*
 * The Project tab: the sections of `src/ui/project/mod.rs`, in its order. A
 * click on a command or a task runs it in a terminal.
 */

export type Section = "Alerts" | "Commands" | "Tasks" | "Ports" | "Environment"

const COMMANDS: ReadonlyArray<[scope: string, rows: Array<[string, string]>]> =
  [
    [
      "This project",
      [
        ["Benchmark", "xlr8 --bench"],
        ["Release build", "cargo build --release"]
      ]
    ],
    ["Global", [["Version", "xlr8 --version"]]]
  ]

const TASKS: ReadonlyArray<
  [file: string, rows: Array<[name: string, command: string]>]
> = [
  [
    "Cargo.toml",
    [
      ["build", "cargo build"],
      ["check", "cargo check"],
      ["test", "cargo test"],
      ["clippy", "cargo clippy"]
    ]
  ],
  [
    "package.json",
    [
      ["dev", "pnpm dev"],
      ["build", "pnpm build"],
      ["lint", "pnpm lint"]
    ]
  ]
]

export default function ProjectPanel({
  t,
  es,
  env,
  serving,
  folded,
  onFold,
  onRun,
  onOpenEnv,
  onOpenBrowser,
  onShowServer,
  onKillServer
}: {
  t: DemoTokens
  es: boolean
  /** The variables of `.env.example`, with their value in `.env`. */
  env: EnvEntry[]
  /** The dev server listens on its port. */
  serving: boolean
  folded: Partial<Record<Section, boolean>>
  onFold: (section: Section) => void
  onRun: (command: string) => void
  onOpenEnv: () => void
  onOpenBrowser: () => void
  onShowServer: () => void
  onKillServer: () => void
}) {
  /** The only value on show. */
  const [shown, setShown] = useState<string | null>(null)
  const [killing, setKilling] = useState(false)
  const missing = missingEnv(env)

  const section = (
    name: Section,
    badge: number,
    children: ComponentChildren,
    alert = false
  ) => (
    <section class="mb-3">
      <button
        type="button"
        aria-expanded={!folded[name]}
        onClick={() => {
          setShown(null)
          onFold(name)
        }}
        class="flex h-7 w-full items-center gap-1.5 rounded-[6px] px-1 text-left text-[13px] font-semibold hover:bg-[var(--hover)]"
        style={{ "--hover": t.elevated }}
      >
        <span style={{ color: t.muted }}>
          <LucideIcon
            name={folded[name] ? "chevron-right" : "chevron-down"}
            size={14}
          />
        </span>
        <span class="flex-1">{name}</span>
        {badge > 0 && (
          <span
            class="min-w-5 rounded-full px-1.5 text-center text-[12px] font-medium tabular-nums"
            style={
              alert
                ? { color: t.error, background: withAlpha(t.error, 0.14) }
                : { color: t.muted, background: t.elevated }
            }
          >
            {badge}
          </span>
        )}
      </button>
      {!folded[name] && children}
    </section>
  )

  const heading = (text: string) => (
    <div
      class="flex h-6 items-center pl-6 text-[12px]"
      style={{ color: t.muted }}
    >
      {text}
    </div>
  )

  const runnable = ([name, command]: [string, string]) => (
    <Row
      key={command}
      t={t}
      icon="play"
      title={name}
      detail={command}
      label={es ? `Ejecutar ${command}` : `Run ${command}`}
      onClick={() => onRun(command)}
    />
  )

  return (
    <div class="min-h-0 flex-1 overflow-y-auto px-1 pt-2 pb-2">
      {section(
        "Alerts",
        missing.length > 0 ? 1 : 0,
        missing.length > 0 ? (
          <Row
            t={t}
            icon="triangle-alert"
            color={t.warning}
            title="Missing in .env"
            detail={missing.join(", ")}
            label={
              es
                ? `Faltan variables en .env: ${missing.join(", ")}. Abrir .env`
                : `Variables missing in .env: ${missing.join(", ")}. Open .env`
            }
            onClick={onOpenEnv}
          />
        ) : (
          heading("No alerts")
        ),
        true
      )}

      {section(
        "Commands",
        COMMANDS.reduce((sum, [, rows]) => sum + rows.length, 0),
        COMMANDS.map(([scope, rows]) => (
          <div key={scope}>
            {heading(scope)}
            {rows.map(runnable)}
          </div>
        ))
      )}

      {section(
        "Tasks",
        TASKS.reduce((sum, [, rows]) => sum + rows.length, 0),
        TASKS.map(([file, rows]) => (
          <div key={file}>
            {heading(file)}
            {rows.map(runnable)}
          </div>
        ))
      )}

      {section(
        "Ports",
        serving ? 1 : 0,
        serving ? (
          <Row
            t={t}
            title="3000"
            detail="node · 18244"
            label={
              es ? "Abrir el puerto 3000 en el navegador" : "Open port 3000"
            }
            onClick={onOpenBrowser}
          >
            <BarButton
              t={t}
              icon="globe"
              size={22}
              iconSize={14}
              label="Open in browser"
              onClick={onOpenBrowser}
            />
            <BarButton
              t={t}
              icon="square-terminal"
              size={22}
              iconSize={14}
              label="Show terminal"
              onClick={onShowServer}
            />
            {killing ? (
              <button
                type="button"
                onClick={() => {
                  setKilling(false)
                  onKillServer()
                }}
                onBlur={() => setKilling(false)}
                class="h-[22px] rounded-[6px] px-1.5 text-[12px] font-medium"
                style={{
                  color: t.error,
                  background: withAlpha(t.error, 0.14)
                }}
              >
                Kill?
              </button>
            ) : (
              <BarButton
                t={t}
                icon="close"
                size={22}
                iconSize={14}
                label="Kill process"
                onClick={() => setKilling(true)}
              />
            )}
          </Row>
        ) : (
          heading("No ports in use")
        )
      )}

      {section(
        "Environment",
        env.length,
        <>
          {heading(".env")}
          {env.map(({ name, value }) => (
            <Row
              key={name}
              t={t}
              title={name}
              detail={
                value === null
                  ? "Missing"
                  : shown === name
                    ? value
                    : "•".repeat(8)
              }
              color={value === null ? t.warning : undefined}
              label={es ? `Abrir .env en ${name}` : `Open .env for ${name}`}
              onClick={onOpenEnv}
            >
              {value !== null && (
                <BarButton
                  t={t}
                  icon={shown === name ? "eye-off" : "eye"}
                  size={22}
                  iconSize={14}
                  label={
                    shown === name
                      ? es
                        ? `Ocultar ${name}`
                        : `Hide ${name}`
                      : es
                        ? `Mostrar ${name}`
                        : `Show ${name}`
                  }
                  onClick={() => setShown(shown === name ? null : name)}
                />
              )}
            </Row>
          ))}
        </>
      )}
    </div>
  )
}

/** A row: what its click does, and its buttons at the right. */
function Row({
  t,
  icon,
  title,
  detail,
  color,
  label,
  onClick,
  children
}: {
  t: DemoTokens
  icon?: IconName
  title: string
  detail: string
  /** Of the icon, or of the detail without one. */
  color?: string
  label: string
  onClick: () => void
  children?: ComponentChildren
}) {
  return (
    <div
      class="flex h-7 items-center gap-0.5 rounded-[6px] pr-1 pl-6 hover:bg-[var(--hover)]"
      style={{ "--hover": t.elevated }}
    >
      <button
        type="button"
        aria-label={label}
        title={detail}
        onClick={onClick}
        class="flex h-full min-w-0 flex-1 items-center gap-1.5 text-left text-[13px]"
      >
        {icon && (
          <span
            class="shrink-0"
            style={{ color: color ?? t.muted }}
          >
            <LucideIcon
              name={icon}
              size={14}
            />
          </span>
        )}
        <span class="shrink-0">{title}</span>
        <span
          class="min-w-0 truncate font-mono text-[12px]"
          style={{ color: (!icon && color) || t.muted }}
        >
          {detail}
        </span>
      </button>
      {children}
    </div>
  )
}
