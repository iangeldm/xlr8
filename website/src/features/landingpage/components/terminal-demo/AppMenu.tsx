import { useEffect, useRef } from "preact/hooks"
import { release } from "@/libs/benchmarks"
import { type IconName, LucideIcon } from "./icons"
import { type DemoTokens, withAlpha } from "./tokens"

/*
 * The menus of the demo (`src/ui/context_menu.rs`): the one of the app under
 * `xlr8` and the right-click one of the panels. Also the notices that some of
 * their rows show.
 */

export interface MenuRow {
  label: string
  icon: IconName
  shortcut?: string
  /** What it shows is open. */
  checked?: boolean
  /** Starts a new part of the menu. */
  group?: boolean
  run: () => void
}

/** A menu over the demo. It takes the focus and closes with `Esc`. */
export function PopupMenu({
  t,
  label,
  rows,
  at,
  trigger,
  onClose
}: {
  t: DemoTokens
  label: string
  rows: MenuRow[]
  /** Its corner, from the one of the demo. */
  at: { x: number; y: number }
  /** The button that opens it, which closes it on its own. */
  trigger?: HTMLElement | null
  onClose: () => void
}) {
  const menu = useRef<HTMLDivElement>(null)
  const buttons = useRef<Array<HTMLButtonElement | null>>([])

  useEffect(() => {
    buttons.current[0]?.focus({ preventScroll: true })
    const press = (e: PointerEvent) => {
      const target = e.target as Node
      if (!menu.current?.contains(target) && !trigger?.contains(target))
        onClose()
    }
    // After the press that opened it.
    const id = window.setTimeout(
      () => window.addEventListener("pointerdown", press),
      0
    )
    return () => {
      clearTimeout(id)
      window.removeEventListener("pointerdown", press)
    }
  }, [])

  const move = (e: KeyboardEvent) => {
    const at = buttons.current.findIndex((b) => b === e.target)
    const last = rows.length - 1
    const next: Record<string, number> = {
      ArrowDown: at === last ? 0 : at + 1,
      ArrowUp: at <= 0 ? last : at - 1,
      Home: 0,
      End: last
    }
    if (e.key === "Escape" || e.key === "Tab") onClose()
    else if (e.key in next)
      buttons.current[next[e.key]]?.focus({ preventScroll: false })
    else return
    e.preventDefault()
    e.stopPropagation()
  }

  return (
    <div
      ref={menu}
      role="menu"
      aria-label={label}
      onKeyDown={move}
      onContextMenu={(e) => e.preventDefault()}
      class="absolute z-30 max-h-[calc(100%-44px)] w-[248px] overflow-y-auto rounded-[10px] p-1"
      style={{
        background: t.elevated,
        color: t.fg,
        left: `${at.x}px`,
        top: `${at.y}px`
      }}
    >
      {rows.map((row, i) => (
        <button
          key={row.label}
          ref={(el) => {
            buttons.current[i] = el
          }}
          type="button"
          role={row.checked === undefined ? "menuitem" : "menuitemcheckbox"}
          aria-checked={row.checked}
          tabIndex={-1}
          onMouseEnter={(e) => e.currentTarget.focus({ preventScroll: true })}
          onClick={() => {
            onClose()
            row.run()
          }}
          class={`flex h-7 w-full items-center gap-2 rounded-[6px] px-2 text-left text-[13px] outline-none focus:bg-[var(--row)] ${
            row.group ? "mt-2" : ""
          }`}
          style={{ "--row": withAlpha(t.fg, 0.07) }}
        >
          <span style={{ color: t.muted }}>
            <LucideIcon
              name={row.icon}
              size={16}
            />
          </span>
          <span class="min-w-0 flex-1 truncate">{row.label}</span>
          {row.checked && (
            <span style={{ color: t.accent }}>
              <LucideIcon
                name="check"
                size={16}
              />
            </span>
          )}
          {row.shortcut && (
            <span
              class="text-[12px]"
              style={{ color: t.muted }}
            >
              {row.shortcut}
            </span>
          )}
        </button>
      ))}
    </div>
  )
}

export type Notice =
  | { kind: "about" }
  | { kind: "up-to-date" }
  /** Something the demo does not have, with its page of the docs. */
  | { kind: "app-only"; name: string; doc: string }

const REPOSITORY = "https://github.com/iangeldm/xlr8"

/** The About dialog, or a toast at the bottom. */
export function NoticeView({
  t,
  es,
  notice,
  onClose
}: {
  t: DemoTokens
  es: boolean
  notice: Notice
  onClose: () => void
}) {
  const close = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    if (notice.kind === "about") close.current?.focus({ preventScroll: true })
    else {
      const id = window.setTimeout(onClose, 8000)
      return () => clearTimeout(id)
    }
  }, [notice])

  if (notice.kind === "about") {
    return (
      <div
        class="absolute inset-0 z-30 flex items-center justify-center bg-black/50 p-4"
        onClick={onClose}
      >
        <div
          role="dialog"
          aria-modal="true"
          aria-label="About xlr8"
          onClick={(e) => e.stopPropagation()}
          onKeyDown={(e) => {
            if (e.key !== "Escape") return
            e.stopPropagation()
            onClose()
          }}
          class="w-full max-w-[400px] rounded-[10px] p-5"
          style={{ background: t.elevated, color: t.fg }}
        >
          <div class="text-[16px] leading-6 font-semibold">
            xlr8 v{release.version}
          </div>
          <p
            class="mt-2 text-[14px] leading-5"
            style={{ color: t.muted }}
          >
            GPU-accelerated terminal for Windows, macOS and Linux. MIT license.
          </p>
          <div class="mt-5 flex flex-wrap justify-end gap-2 text-[13px] font-medium">
            {[
              ["Release notes", `/releases/tag/v${release.version}`],
              ["GitHub", ""]
            ].map(([label, path]) => (
              <a
                key={label}
                href={REPOSITORY + path}
                target="_blank"
                rel="noopener noreferrer"
                class="flex h-7 items-center rounded-[6px] px-3"
                style={{ background: t.border }}
              >
                {label}
              </a>
            ))}
            <button
              ref={close}
              type="button"
              onClick={onClose}
              class="h-7 rounded-[6px] px-3"
              style={{ background: t.accent, color: t.onAccent }}
            >
              Close
            </button>
          </div>
        </div>
      </div>
    )
  }

  return (
    <div
      role="status"
      class="absolute right-3 bottom-10 left-3 z-30 ml-auto flex max-w-[360px] items-center gap-3 rounded-[10px] py-2 pr-2 pl-4 text-[13px]"
      style={{ background: t.elevated, color: t.fg }}
    >
      <span class="min-w-0 flex-1">
        {notice.kind === "up-to-date" ? (
          "xlr8 is up to date"
        ) : (
          <>
            <span class="font-medium">{notice.name}</span>
            <span style={{ color: t.muted }}>
              {" · "}
              {es ? "Disponible en la aplicación" : "Available in the app"}
            </span>
          </>
        )}
      </span>
      {notice.kind === "app-only" && (
        <a
          href={`${es ? "/es" : ""}/docs/daily-use/${notice.doc}`}
          class="shrink-0 underline underline-offset-2"
          style={{ color: t.accent }}
        >
          {es ? "Ver cómo es" : "Read more"}
        </a>
      )}
      <button
        type="button"
        aria-label={es ? "Cerrar aviso" : "Close notice"}
        onClick={onClose}
        class="flex h-6 w-6 shrink-0 items-center justify-center"
        style={{ color: t.muted }}
      >
        <LucideIcon
          name="close"
          size={14}
        />
      </button>
    </div>
  )
}
