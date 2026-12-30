import type { ComponentChildren } from "preact"
import { useState } from "preact/hooks"
import { type IconName, LucideIcon } from "./icons"
import { type DemoTokens, withAlpha } from "./tokens"

/* Shared xlr8 widgets (`src/ui/widgets.rs`) drawn with the demo tokens. */

/** Chip: `chip_background`, `RADIUS_SM`, a 14 px icon and a 12 px label. */
export function Chip({
  t,
  icon,
  label,
  color
}: {
  t: DemoTokens
  icon?: IconName
  label: string
  color?: string
}) {
  return (
    <span
      class="inline-flex h-5 shrink-0 items-center gap-1 rounded-[4px] px-2 text-[12px] leading-4"
      style={{
        background: t.elevated,
        color: color ?? t.muted
      }}
    >
      {icon && (
        <LucideIcon
          name={icon}
          size={13}
        />
      )}
      <span class="truncate">{label}</span>
    </span>
  )
}

/** Badge: an icon and a label in a tone over a 14 % tint of it. */
export function Badge({
  icon,
  label,
  color
}: {
  icon?: IconName
  label?: string
  color: string
}) {
  return (
    <span
      class="inline-flex h-5 shrink-0 items-center gap-0.5 rounded-[4px] px-1.5 font-mono text-[11.5px] tabular-nums"
      style={{ color, background: withAlpha(color, 0.14) }}
    >
      {icon && (
        <LucideIcon
          name={icon}
          size={13}
        />
      )}
      {label && <span>{label}</span>}
    </span>
  )
}

/**
 * Square icon button of the bars (`widgets::bar_button`): muted at rest,
 * `accent` over the grey on hover, the grey alone when selected.
 */
export function BarButton({
  t,
  icon,
  size = 28,
  iconSize = 18,
  label,
  active = false,
  onClick,
  badge,
  children
}: {
  t: DemoTokens
  icon: IconName
  size?: number
  iconSize?: number
  label: string
  active?: boolean
  onClick?: () => void
  badge?: number
  children?: ComponentChildren
}) {
  const [hover, setHover] = useState(false)
  return (
    <button
      type="button"
      onClick={(e) => {
        e.stopPropagation()
        onClick?.()
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      title={label}
      aria-label={label}
      aria-pressed={active}
      class="relative flex shrink-0 items-center justify-center rounded-[6px] transition-colors duration-[90ms] focus-visible:outline-2 focus-visible:outline-offset-1"
      style={{
        width: `${size}px`,
        height: `${size}px`,
        color: hover ? t.accent : active ? t.fg : t.muted,
        background: active || hover ? t.elevated : "transparent",
        outlineColor: t.accent
      }}
    >
      <LucideIcon
        name={icon}
        size={iconSize}
      />
      {badge !== undefined && badge > 0 && (
        <span
          class="absolute -top-0.5 -right-1 flex h-3.5 min-w-3.5 items-center justify-center rounded-full px-1 text-[10px] leading-none font-semibold tabular-nums"
          style={{ background: t.accent, color: t.onAccent }}
        >
          {badge}
        </span>
      )}
      {children}
    </button>
  )
}

/** Text field: a filled well with its icon. */
export function SearchField({
  t,
  value,
  onValue,
  placeholder,
  label
}: {
  t: DemoTokens
  value: string
  onValue: (value: string) => void
  placeholder: string
  label: string
}) {
  return (
    <label
      class="flex h-7 items-center gap-2 rounded-[6px] px-2"
      style={{ background: t.elevated, color: t.muted }}
    >
      <LucideIcon
        name="search"
        size={14}
      />
      <input
        type="text"
        value={value}
        onInput={(e) => onValue(e.currentTarget.value)}
        placeholder={placeholder}
        aria-label={label}
        class="w-full min-w-0 bg-transparent text-[13px] outline-none"
        style={{ color: t.fg }}
      />
    </label>
  )
}
