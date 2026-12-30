import { useState } from "preact/hooks"
import { copyToClipboard } from "@/libs/clipboard"
import type { Locale } from "@/libs/i18n"

type TargetOS = "macOS" | "Linux" | "Windows"

interface Props {
  locale?: Locale
}

const COPY: Record<
  Locale,
  {
    currentMachine: string
    newMachine: string
    bundleItems: Array<{ name: string; detail: string }>
    packaging: string
    simulate: string
    identical: string
    importing: string
    checks: [string, string, string]
    copied: string
    copyCmd: string
  }
> = {
  en: {
    currentMachine: "CURRENT MACHINE",
    newMachine: "NEW MACHINE",
    bundleItems: [
      { name: "config.json", detail: "Font, layout & bindings" },
      { name: "themes/my-theme.json", detail: "Custom palette" },
      { name: "profiles.json", detail: "Shells & directories" },
      { name: "keybindings.json", detail: "Custom shortcuts" }
    ],
    packaging: "Packaging configuration...",
    simulate: "↻ Simulate export",
    identical: "● Identical",
    importing: "◌ Importing...",
    checks: [
      "Custom theme applied",
      "Layout and panels restored",
      "Keybindings and profiles ready"
    ],
    copied: "Copied ✓",
    copyCmd: "Copy command"
  },
  es: {
    currentMachine: "EQUIPO ACTUAL",
    newMachine: "NUEVA MÁQUINA",
    bundleItems: [
      { name: "config.json", detail: "Fuente, layout y atajos" },
      { name: "themes/mi-tema.json", detail: "Paleta personalizada" },
      { name: "profiles.json", detail: "Shells y directorios" },
      { name: "keybindings.json", detail: "Atajos propios" }
    ],
    packaging: "Empaquetando configuración...",
    simulate: "↻ Simular exportación",
    identical: "● Idéntica",
    importing: "◌ Importando...",
    checks: [
      "Tema propio aplicado",
      "Layout y paneles restaurados",
      "Atajos y perfiles listos"
    ],
    copied: "Copiado ✓",
    copyCmd: "Copiar comando"
  }
}

export default function ExportFlowDemo({ locale = "en" }: Props) {
  const [stage, setStage] = useState<"idle" | "exporting" | "synced">("synced")
  const [targetOs, setTargetOs] = useState<TargetOS>("macOS")
  const [copiedCmd, setCopiedCmd] = useState<boolean>(false)

  const copy = COPY[locale] ?? COPY.en

  const triggerTransfer = (os?: TargetOS) => {
    if (os) setTargetOs(os)
    setStage("exporting")
    window.setTimeout(() => {
      setStage("synced")
    }, 850)
  }

  const handleCopyExport = async () => {
    await copyToClipboard("xlr8 export --out xlr8-bundle.json")
    setCopiedCmd(true)
    window.setTimeout(() => setCopiedCmd(false), 1400)
  }

  return (
    <div class="space-y-10">
      {/* Interactive 3-column flow on pure black — no boxy card walls */}
      <div class="grid items-center gap-8 lg:grid-cols-12">
        {/* Origin machine */}
        <div class="lg:col-span-4">
          <div class="flex items-center justify-between font-mono text-xs text-xlr8-dim">
            <span>{copy.currentMachine}</span>
            <span class="text-xlr8-fg">Windows</span>
          </div>
          <div class="mt-4 rounded-[10px] bg-xlr8-elevated px-5 py-3">
            {copy.bundleItems.map((item) => (
              <div
                key={item.name}
                class="flex items-center justify-between gap-3 py-2 font-mono text-xs"
              >
                <span class="text-xlr8-fg">{item.name}</span>
                <span class="text-xlr8-dim">{item.detail}</span>
              </div>
            ))}
          </div>
        </div>

        {/* Animated Transfer Bridge */}
        <div class="flex flex-col items-center justify-center gap-4 lg:col-span-4">
          <div class="relative flex w-full items-center justify-center py-2">
            <div class="absolute inset-x-0 h-px bg-xlr8-border" />
            <div
              class={`absolute left-0 h-[2px] bg-xlr8-blue transition-all duration-700 ease-out ${
                stage === "exporting"
                  ? "w-1/2 opacity-100"
                  : stage === "synced"
                    ? "w-full opacity-100"
                    : "w-0 opacity-0"
              }`}
            />
            <button
              type="button"
              onClick={() => triggerTransfer()}
              class="relative z-10 inline-flex items-center gap-2 rounded-md bg-xlr8-elevated px-4 py-2 font-mono text-xs whitespace-nowrap text-xlr8-fg transition-transform hover:scale-105 active:scale-95"
            >
              <span
                class={`h-2 w-2 rounded-full ${
                  stage === "exporting"
                    ? "animate-ping bg-xlr8-blue"
                    : "bg-xlr8-success"
                }`}
              />
              <span>xlr8-bundle.json</span>
              <span class="text-xlr8-dim">4.2 KB</span>
            </button>
          </div>

          <button
            type="button"
            onClick={() => triggerTransfer()}
            class="font-mono text-xs text-xlr8-blue transition-opacity hover:opacity-80"
          >
            {stage === "exporting" ? copy.packaging : copy.simulate}
          </button>
        </div>

        {/* Destination machine */}
        <div class="lg:col-span-4">
          <div class="flex items-center justify-between font-mono text-xs">
            <span class="text-xlr8-dim">{copy.newMachine}</span>
            <div class="flex items-center gap-1">
              {(["macOS", "Linux", "Windows"] as const).map((os) => (
                <button
                  key={os}
                  type="button"
                  onClick={() => triggerTransfer(os)}
                  class={`rounded-md px-2.5 py-0.5 text-[11px] transition-colors ${
                    targetOs === os
                      ? "bg-xlr8-elevated font-medium text-xlr8-fg"
                      : "text-xlr8-muted hover:text-xlr8-fg"
                  }`}
                >
                  {os}
                </button>
              ))}
            </div>
          </div>

          <div
            class={`mt-4 rounded-[10px] bg-xlr8-elevated p-5 font-mono text-xs transition-all duration-500 ${
              stage === "synced" ? "opacity-100" : "opacity-50"
            }`}
          >
            <div class="flex items-center justify-between">
              <span class="text-xlr8-fg">xlr8 · {targetOs}</span>
              <span
                class={
                  stage === "synced" ? "text-xlr8-success" : "text-xlr8-blue"
                }
              >
                {stage === "synced" ? copy.identical : copy.importing}
              </span>
            </div>
            <div class="mt-4 space-y-1.5 text-[11.5px] text-xlr8-muted">
              {copy.checks.map((line) => (
                <div key={line}>
                  <span class="text-xlr8-blue">✓</span> {line}
                </div>
              ))}
            </div>
          </div>
        </div>
      </div>

      {/* Single clean CLI strip */}
      <div class="flex flex-wrap items-center justify-between gap-4 rounded-[10px] bg-xlr8-elevated px-5 py-4 font-mono text-xs">
        <div class="flex flex-wrap items-center gap-3 text-xlr8-muted">
          <span>
            <span class="text-xlr8-blue">$</span> xlr8 export --out
            xlr8-bundle.json
          </span>
          <span class="text-xlr8-dim">→</span>
          <span>
            <span class="text-xlr8-blue">$</span> xlr8 import xlr8-bundle.json
          </span>
        </div>
        <button
          type="button"
          onClick={handleCopyExport}
          class="text-xlr8-blue transition-opacity hover:opacity-80"
        >
          {copiedCmd ? copy.copied : copy.copyCmd}
        </button>
      </div>
    </div>
  )
}
