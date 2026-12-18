import type { APIRoute } from "astro"

export const GET: APIRoute = () => {
  const manifest = {
    id: "/remote",
    name: "xlr8 Remote",
    short_name: "xlr8 Remote",
    description: "The terminals of your computer, over your Tailscale network.",
    start_url: "/remote",
    scope: "/remote",
    display: "standalone",
    orientation: "any",
    background_color: "#000000",
    theme_color: "#000000",
    lang: "en",
    icons: [
      { src: "/icon-192.png", sizes: "192x192", type: "image/png" },
      { src: "/icon-512.png", sizes: "512x512", type: "image/png" },
      {
        src: "/icon-maskable-512.png",
        sizes: "512x512",
        type: "image/png",
        purpose: "maskable"
      }
    ]
  }

  return new Response(JSON.stringify(manifest, null, 2), {
    headers: { "Content-Type": "application/manifest+json; charset=utf-8" }
  })
}
