/**
 * Latest published xlr8 release. Bump `version` after each GitHub Release:
 * every download link on the site is built from it.
 */

const REPO_URL = "https://github.com/iangelmanuel/xlr8"

export const RELEASE_VERSION = "1.14.0"

export type Platform = "windows" | "macos" | "linux"

export interface ReleaseAsset {
  /** File name as uploaded to the GitHub Release. */
  file: string
  /** Short format label shown on buttons (".msi", ".dmg"...). */
  format: string
  url: string
}

const tag = `v${RELEASE_VERSION}`
const asset = (file: string, format: string): ReleaseAsset => ({
  file,
  format,
  url: `${REPO_URL}/releases/download/${tag}/${file}`
})

/** Every installer of the release, the recommended one first per platform. */
export const RELEASE_ASSETS: Record<Platform, ReleaseAsset[]> = {
  windows: [
    asset(`xlr8-${tag}-windows-x86_64.msi`, ".msi"),
    asset(`xlr8-${tag}-windows-x86_64.zip`, ".zip")
  ],
  macos: [asset(`xlr8-${tag}-macos-universal.dmg`, ".dmg")],
  linux: [
    asset(`xlr8_${RELEASE_VERSION}_amd64.deb`, ".deb"),
    asset(`xlr8-${tag}-linux-x86_64.AppImage`, ".AppImage"),
    asset(`xlr8-${tag}-linux-x86_64.tar.gz`, ".tar.gz")
  ]
}

export const PLATFORM_LABELS: Record<Platform, string> = {
  windows: "Windows",
  macos: "macOS",
  linux: "Linux"
}

/** Release page with every asset and SHA256SUMS.txt. */
export const RELEASE_PAGE_URL = `${REPO_URL}/releases/tag/${tag}`
export const CHECKSUMS_URL = asset("SHA256SUMS.txt", ".txt").url
