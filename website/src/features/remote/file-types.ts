/** How the Files view shows a file, from its name. */

export type Shown = "image" | "video" | "audio" | "pdf" | "markdown" | "text"

const TYPES: [shown: Shown, mime: string, extensions: string[]][] = [
  ["image", "image/png", ["png"]],
  ["image", "image/jpeg", ["jpg", "jpeg"]],
  ["image", "image/gif", ["gif"]],
  ["image", "image/webp", ["webp"]],
  ["image", "image/avif", ["avif"]],
  ["image", "image/bmp", ["bmp"]],
  ["image", "image/svg+xml", ["svg"]],
  ["image", "image/x-icon", ["ico"]],
  ["video", "video/mp4", ["mp4", "m4v"]],
  ["video", "video/quicktime", ["mov"]],
  ["video", "video/webm", ["webm"]],
  ["audio", "audio/mpeg", ["mp3"]],
  ["audio", "audio/wav", ["wav"]],
  ["audio", "audio/mp4", ["m4a"]],
  ["audio", "audio/ogg", ["ogg"]],
  ["pdf", "application/pdf", ["pdf"]],
  ["markdown", "text/markdown", ["md", "mdx", "markdown"]]
]

export function fileType(name: string): { shown: Shown; mime: string } {
  const extension = name.slice(name.lastIndexOf(".") + 1).toLowerCase()
  const found = TYPES.find(([, , list]) => list.includes(extension))
  return found
    ? { shown: found[0], mime: found[1] }
    : { shown: "text", mime: "application/octet-stream" }
}

export function sizeLabel(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}
