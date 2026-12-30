import type { ComponentChildren } from "preact"
import { useMemo, useState } from "preact/hooks"
import themesData from "@/config/themes.json"
import { copyToClipboard } from "@/libs/clipboard"
import type { Locale } from "@/libs/i18n"
import Preview from "./customize/Preview"
import {
  COLORS,
  DEFAULTS,
  DEFAULT_THEME,
  GROUPS,
  type Group,
  type Option,
  type Settings,
  buildConfig
} from "./customize/options"
import { type Theme, resolveColors, themeColor } from "./customize/theme"
import { LucideIcon } from "./terminal-demo/icons"

/*
 * The playground of config.json: every control is a key of the app, and the
 * file it writes gives in xlr8 what the window shows here.
 */

const THEMES = themesData as Theme[]

const FONTS = [
  "Cascadia Code",
  "Cascadia Mono",
  "Consolas",
  "Fira Code",
  "Geist Mono",
  "Hack",
  "IBM Plex Mono",
  "Iosevka",
  "JetBrains Mono",
  "Menlo",
  "SF Mono",
  "Source Code Pro",
  "Ubuntu Mono"
]

const ACCENTS = [
  "#61a4ff",
  "#bc8cff",
  "#3fb950",
  "#f69220",
  "#ff5f57",
  "#39c5cf"
]

const COPY = {
  en: {
    groups: "Options",
    theme: "Theme",
    accents: "Accent",
    moreColors: "More colors",
    more: "More options",
    restore: "Back to the default",
    systemFont: "The system's",
    preview: "Preview of xlr8 with these options",
    reset: "Reset",
    copy: "Copy config.json",
    copied: "Copied",
    download: "Download",
    view: "View file",
    note: "If you already have a config.json, copy only the keys you want.",
    docs: "Where it goes",
    href: "/docs/configuration/config-json"
  },
  es: {
    groups: "Opciones",
    theme: "Tema",
    accents: "Acento",
    moreColors: "Más colores",
    more: "Más opciones",
    restore: "Volver al valor por defecto",
    systemFont: "La del sistema",
    preview: "Vista previa de xlr8 con estas opciones",
    reset: "Restablecer",
    copy: "Copiar config.json",
    copied: "Copiado",
    download: "Descargar",
    view: "Ver archivo",
    note: "Si ya tienes un config.json, copia solo las claves que quieras.",
    docs: "Dónde va",
    href: "/es/docs/configuration/config-json"
  }
}

const segment = (active: boolean) =>
  `min-h-8 rounded-md px-2 text-sm transition-colors ${
    active
      ? "bg-xlr8-border text-xlr8-fg"
      : "text-xlr8-muted hover:text-xlr8-fg"
  }`

const quiet = "min-h-8 text-sm text-xlr8-muted hover:text-xlr8-fg"

export default function ThemePlayground({
  locale = "en"
}: {
  locale?: Locale
}) {
  const copy = COPY[locale]
  const [themeName, setThemeName] = useState(DEFAULT_THEME)
  const [settings, setSettings] = useState<Settings>(DEFAULTS)
  const [groupId, setGroupId] = useState<Group["id"]>("theme")
  const [more, setMore] = useState(false)
  const [fileOpen, setFileOpen] = useState(false)
  /** The file left the page: time to say what to do with it. */
  const [taken, setTaken] = useState(false)
  const [copied, setCopied] = useState(false)

  const theme = THEMES.find((one) => one.name === themeName) ?? THEMES[0]
  const group = GROUPS.find((one) => one.id === groupId) ?? GROUPS[0]
  const colors = useMemo(
    () => resolveColors(theme, settings),
    [theme, settings]
  )
  const json = useMemo(
    () => JSON.stringify(buildConfig(theme.name, settings), null, 2),
    [theme, settings]
  )
  const changed = theme.name !== DEFAULT_THEME || settings !== DEFAULTS

  const set = (key: string, value: Settings[string]) =>
    setSettings((old) => ({ ...old, [key]: value }))

  const handleCopy = async () => {
    await copyToClipboard(json)
    setTaken(true)
    setCopied(true)
    window.setTimeout(() => setCopied(false), 1500)
  }

  const handleDownload = () => {
    const url = URL.createObjectURL(
      new Blob([json + "\n"], { type: "application/json" })
    )
    const link = document.createElement("a")
    link.href = url
    link.download = "config.json"
    link.click()
    URL.revokeObjectURL(url)
    setTaken(true)
  }

  const row = (option: Option) => (
    <OptionRow
      key={option.key}
      option={option}
      locale={locale}
      settings={settings}
      onChange={(value) => set(option.key, value)}
    />
  )
  const extra = group.options.filter((option) => option.more)
  const toggle = (
    <button
      type="button"
      aria-expanded={more}
      onClick={() => setMore(!more)}
      class={`flex items-center gap-1 ${quiet}`}
    >
      {groupId === "theme" ? copy.moreColors : copy.more}
      <span class={`transition-transform ${more ? "rotate-180" : ""}`}>
        <LucideIcon
          name="chevron-down"
          size={16}
        />
      </span>
    </button>
  )

  return (
    <div class="grid gap-x-10 gap-y-6 lg:grid-cols-[300px_minmax(0,1fr)]">
      <div class="order-1 -ml-2 min-w-0 pl-2 lg:order-none lg:h-[560px] lg:overflow-y-auto lg:pr-2">
        <div
          class="-ml-2 flex"
          role="group"
          aria-label={copy.groups}
        >
          {GROUPS.map(({ id, label }) => (
            <button
              key={id}
              type="button"
              aria-pressed={id === groupId}
              onClick={() => {
                setGroupId(id)
                setMore(false)
              }}
              class={segment(id === groupId)}
            >
              {label[locale]}
            </button>
          ))}
        </div>

        <div class="mt-6 space-y-4">
          {groupId === "theme" ? (
            <ThemeOptions
              locale={locale}
              theme={theme}
              settings={settings}
              more={more}
              toggle={toggle}
              onTheme={setThemeName}
              onColor={set}
            />
          ) : (
            group.options.filter((option) => !option.more).map(row)
          )}
          {extra.length > 0 && toggle}
          {more && extra.map(row)}
        </div>
      </div>

      <div
        role="img"
        aria-label={copy.preview}
        class="min-w-0 select-none"
      >
        <Preview
          settings={settings}
          colors={colors}
          classic={
            groupId === "terminal" && settings["blocks.enabled"] === true
          }
        />
      </div>

      <div class="order-2 min-w-0 lg:order-none lg:col-start-2">
        <div class="flex flex-wrap items-center gap-x-5 gap-y-2">
          <button
            type="button"
            onClick={handleCopy}
            class="min-h-9 rounded-md bg-xlr8-blue px-3.5 text-sm font-medium text-xlr8-on-accent hover:bg-xlr8-accent-hover"
          >
            <span aria-live="polite">{copied ? copy.copied : copy.copy}</span>
          </button>
          <button
            type="button"
            onClick={handleDownload}
            class={quiet}
          >
            {copy.download}
          </button>
          <button
            type="button"
            aria-expanded={fileOpen}
            onClick={() => setFileOpen(!fileOpen)}
            class={quiet}
          >
            {copy.view}
          </button>
          {changed && (
            <button
              type="button"
              onClick={() => {
                setThemeName(DEFAULT_THEME)
                setSettings(DEFAULTS)
              }}
              class={`ml-auto ${quiet}`}
            >
              {copy.reset}
            </button>
          )}
        </div>
        {fileOpen && (
          <pre
            tabIndex={0}
            class="mt-4 max-h-80 overflow-auto rounded-[10px] bg-xlr8-elevated p-4 font-mono text-[13px] leading-relaxed text-xlr8-muted"
          >
            <code>{json}</code>
          </pre>
        )}
        {(fileOpen || taken) && (
          <p class="mt-3 text-sm text-xlr8-muted">
            {copy.note}{" "}
            <a
              href={copy.href}
              class="text-xlr8-blue underline underline-offset-4 hover:text-xlr8-accent-hover"
            >
              {copy.docs}
            </a>
          </p>
        )}
      </div>
    </div>
  )
}

function ThemeOptions({
  locale,
  theme,
  settings,
  more,
  toggle,
  onTheme,
  onColor
}: {
  locale: Locale
  theme: Theme
  settings: Settings
  more: boolean
  toggle: ComponentChildren
  onTheme: (name: string) => void
  onColor: (key: string, value: string | null) => void
}) {
  const copy = COPY[locale]
  const path = (key: string) => `appearance.${theme.variant}.${key}`
  const valueOf = (key: string) =>
    (settings[path(key)] as string | null | undefined) ?? null
  const accent = valueOf("accent") ?? themeColor(theme, "accent")

  return (
    <>
      <div>
        <p class="text-sm text-xlr8-fg">{theme.name}</p>
        <div
          role="group"
          aria-label={copy.theme}
          class="mt-2 -ml-1 grid w-fit grid-cols-5 gap-1"
        >
          {THEMES.map((one) => (
            <Swatch
              key={one.name}
              label={one.name}
              active={one.name === theme.name}
              color={one.background}
              dot={one.ui.accent}
              onClick={() => onTheme(one.name)}
            />
          ))}
        </div>
      </div>

      <div>
        <p class="text-sm text-xlr8-fg">{copy.accents}</p>
        <div
          role="group"
          aria-label={copy.accents}
          class="mt-2 -ml-1 flex gap-1"
        >
          {ACCENTS.map((hex) => (
            <Swatch
              key={hex}
              label={`${copy.accents} ${hex}`}
              active={accent.toLowerCase() === hex}
              color={hex}
              onClick={() => onColor(path("accent"), hex)}
            />
          ))}
        </div>
      </div>

      {toggle}
      {more &&
        COLORS.map(({ key, label }) => {
          const own = valueOf(key)
          const id = `customize-${key}`
          return (
            <div
              key={key}
              class="flex min-h-8 items-center gap-2 text-sm"
            >
              <label
                for={id}
                class="mr-auto text-xlr8-fg"
              >
                {label[locale]}
              </label>
              {own && (
                <RestoreButton
                  label={copy.restore}
                  onClick={() => onColor(path(key), null)}
                />
              )}
              <input
                id={id}
                type="color"
                title={own ?? themeColor(theme, key)}
                value={own ?? themeColor(theme, key)}
                onInput={(e) => onColor(path(key), e.currentTarget.value)}
                class="h-7 w-9 cursor-pointer rounded-md bg-xlr8-border p-1"
              />
            </div>
          )
        })}
    </>
  )
}

function Swatch({
  label,
  active,
  color,
  dot,
  onClick
}: {
  label: string
  active: boolean
  color: string
  dot?: string
  onClick: () => void
}) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      aria-pressed={active}
      onClick={onClick}
      class="flex h-9 w-9 items-center justify-center"
    >
      <span
        class={`flex h-6 w-6 items-center justify-center rounded-full ring-offset-2 ring-offset-xlr8-bg ${
          active ? "ring-2 ring-xlr8-fg" : "ring-1 ring-xlr8-border"
        }`}
        style={{ background: color }}
      >
        {dot && (
          <span
            class="h-2 w-2 rounded-full"
            style={{ background: dot }}
          />
        )}
      </span>
    </button>
  )
}

function RestoreButton({
  label,
  onClick
}: {
  label: string
  onClick: () => void
}) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={onClick}
      class="flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-xlr8-muted hover:text-xlr8-fg"
    >
      <LucideIcon
        name="rotate-ccw"
        size={14}
      />
    </button>
  )
}

/** One option in one line: its name and its control. */
function OptionRow({
  option,
  locale,
  settings,
  onChange
}: {
  option: Option
  locale: Locale
  settings: Settings
  onChange: (value: Settings[string]) => void
}) {
  const copy = COPY[locale]
  const id = `customize-${option.key.replaceAll(".", "-")}`
  const value = settings[option.key]
  const modified = JSON.stringify(value) !== JSON.stringify(option.value)
  const isRange = option.kind === "range" || option.kind === "auto-range"
  const labelled = isRange || option.kind === "font"
  const name = option.label[locale]
  const shown =
    option.kind === "auto-range" && value === null
      ? option.auto(settings)
      : value

  const choices =
    option.kind === "choice" || option.kind === "items"
      ? Object.entries(option.choices)
      : []
  const isChosen = (choice: string) =>
    Array.isArray(value) ? value.includes(choice) : value === choice
  const choose = (choice: string) => {
    if (option.kind !== "items") return onChange(choice)
    // In the order of the app, whatever the order of the clicks.
    onChange(
      option.value.filter((item) =>
        item === choice ? !isChosen(item) : isChosen(item)
      )
    )
  }

  return (
    <div>
      <div
        class={`flex min-h-8 items-center gap-x-3 text-sm ${choices.length ? "flex-wrap" : ""}`}
        title={option.key}
      >
        {labelled ? (
          <label
            for={id}
            class={isRange ? "w-32 shrink-0 text-xlr8-fg" : "text-xlr8-fg"}
          >
            {name}
          </label>
        ) : (
          <span
            id={id}
            class="mr-auto text-xlr8-fg"
          >
            {name}
          </span>
        )}

        {isRange && (
          <>
            <input
              id={id}
              type="range"
              min={option.min}
              max={option.max}
              step={option.step}
              value={shown as number}
              onInput={(e) => onChange(e.currentTarget.valueAsNumber)}
              class="h-6 min-w-0 flex-1 cursor-pointer accent-xlr8-blue"
            />
            {modified ? (
              <button
                type="button"
                title={copy.restore}
                aria-label={`${name}: ${copy.restore}`}
                onClick={() => onChange(option.value)}
                class="min-h-7 w-11 shrink-0 text-right text-xlr8-fg tabular-nums hover:text-xlr8-blue"
              >
                {String(shown)}
              </button>
            ) : (
              <span class="w-11 shrink-0 text-right text-xlr8-muted tabular-nums">
                {String(shown)}
              </span>
            )}
          </>
        )}

        {option.kind === "font" && (
          <>
            <input
              id={id}
              type="text"
              list={`${id}-list`}
              value={(value as string | null) ?? ""}
              placeholder={copy.systemFont}
              spellcheck={false}
              maxLength={80}
              onInput={(e) => onChange(e.currentTarget.value.trim() || null)}
              class="ml-auto h-8 w-44 rounded-md bg-xlr8-elevated px-2.5 text-sm text-xlr8-fg placeholder:text-xlr8-muted"
            />
            <datalist id={`${id}-list`}>
              {FONTS.map((font) => (
                <option
                  key={font}
                  value={font}
                />
              ))}
            </datalist>
          </>
        )}

        {option.kind === "switch" && (
          <button
            type="button"
            role="switch"
            aria-checked={value === true}
            aria-labelledby={id}
            onClick={() => onChange(value !== true)}
            class={`flex h-6 w-10 shrink-0 items-center rounded-full p-0.5 transition-colors ${
              value === true ? "bg-xlr8-blue" : "bg-[#6b6b6b]"
            }`}
          >
            <span
              class={`h-5 w-5 rounded-full bg-white transition-transform ${
                value === true ? "translate-x-4" : ""
              }`}
            />
          </button>
        )}

        {choices.length > 0 && (
          <div
            role="group"
            aria-labelledby={id}
            class="-mr-2 flex"
          >
            {choices.map(([choice, text]) => (
              <button
                key={choice}
                type="button"
                aria-pressed={isChosen(choice)}
                onClick={() => choose(choice)}
                class={segment(isChosen(choice))}
              >
                {typeof text === "string" ? text : text[locale]}
              </button>
            ))}
          </div>
        )}
      </div>

      {option.hint && modified && (
        <p class="mt-1 text-[13px] leading-snug text-xlr8-muted">
          {option.hint[locale]}
        </p>
      )}
    </div>
  )
}
