/** Line icons drawn for the remote app: one 24px grid and one stroke. */

const PATHS = {
  sessions: "M4 5h16v4H4zM4 15h16v4H4z",
  terminal: "M3 5h18v14H3zM7 9l3 3-3 3M13 15h4",
  settings: "M4 7h9M17 7h3M4 17h3M11 17h9M15 4.5v5M9 14.5v5",
  fit: "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5",
  unfit: "M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5",
  copy: "M9 9h11v11H9zM5 15H4V4h11v1",
  paste: "M9 5H6v16h12V5h-3M9 3h6v4H9z",
  refresh: "M20 12a8 8 0 1 1-2.4-5.7M20 4v5h-5",
  keyboard: "M3 6h18v12H3zM7 10h.01M11 10h.01M15 10h.01M7 14h10",
  send: "M5 12h13M13 6l6 6-6 6",
  enter: "M19 5v6a3 3 0 0 1-3 3H6M10 10l-4 4 4 4",
  left: "M19 12H5M11 6l-6 6 6 6",
  right: "M5 12h14M13 6l6 6-6 6",
  up: "M12 19V5M6 11l6-6 6 6",
  down: "M12 5v14M6 13l6 6 6-6",
  close: "M6 6l12 12M18 6L6 18",
  plus: "M12 5v14M5 12h14",
  chevron: "M7 10l5 5 5-5",
  folder: "M3 6h6l2 2h10v11H3z",
  prompt: "M9 6l6 6-6 6",
  stop: "M7 7h10v10H7z",
  blocks: "M4 4h16v6H4zM4 14h16v6H4zM7 7h5M7 17h7",
  files: "M3 6h6l2 2h10v11H3z",
  changes:
    "M7 4v10M7 18.5v.01M17 10v10M17 5.5v.01M7 14a2.5 2.5 0 1 0 0 5M17 5a2.5 2.5 0 1 0 0 5",
  web: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18",
  project: "M4 6h16M4 12h16M4 18h10",
  back: "M19 12H5M11 6l-6 6 6 6",
  download: "M12 4v11M7 10l5 5 5-5M5 20h14",
  restart: "M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5M10 9v6l5-3z",
  star: "M12 3l2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-3-5.6 3 1.1-6.2L3 9.6l6.2-.9z"
} as const

export type IconName = keyof typeof PATHS

const SVG = "http://www.w3.org/2000/svg"

export function icon(name: IconName): SVGSVGElement {
  const svg = document.createElementNS(SVG, "svg")
  svg.setAttribute("viewBox", "0 0 24 24")
  svg.setAttribute("class", "icon")
  svg.setAttribute("aria-hidden", "true")
  const path = document.createElementNS(SVG, "path")
  path.setAttribute("d", PATHS[name])
  svg.append(path)
  return svg
}
