// @ts-check
import { defineConfig } from "astro/config"
import preact from "@astrojs/preact"
import starlight from "@astrojs/starlight"
import tailwindcss from "@tailwindcss/vite"
import { STARLIGHT_CONFIG } from "./src/config/starlight"

export default defineConfig({
  site: "https://xlr8-terminal-website.vercel.app",
  output: "static",
  trailingSlash: "never",
  compressHTML: true,
  prefetch: true,
  integrations: [
    preact({ include: ["**/*.tsx", "**/*.jsx"] }),
    starlight(STARLIGHT_CONFIG)
  ],
  vite: {
    plugins: [tailwindcss()]
  }
})
