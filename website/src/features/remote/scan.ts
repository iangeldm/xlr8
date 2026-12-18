/** Reads a QR code with the camera. `jsqr` is loaded only when used. */
import { el, sheet } from "./ui"

/** Calls `found` with each code read until it returns `true`. */
export async function scan(found: (text: string) => boolean): Promise<void> {
  const [{ default: jsQR }, stream] = await Promise.all([
    import("jsqr"),
    navigator.mediaDevices.getUserMedia({
      video: { facingMode: "environment" }
    })
  ])
  const video = el("video", { playsInline: true, muted: true })
  video.srcObject = stream
  const canvas = el("canvas")
  const context = canvas.getContext("2d", { willReadFrequently: true })
  let open = true
  const stop = () => {
    open = false
    stream.getTracks().forEach((track) => track.stop())
  }
  const close = sheet(
    "Scan the code on the computer",
    video,
    el("p", { className: "hint", textContent: "Settings → Remote → Pair" })
  )
  const dialog = video.closest("dialog")
  await video.play()

  const tick = () => {
    if (!open || !dialog?.isConnected) {
      stop()
      return
    }
    const { videoWidth: width, videoHeight: height } = video
    if (context && width && height) {
      canvas.width = width
      canvas.height = height
      context.drawImage(video, 0, 0, width, height)
      const image = context.getImageData(0, 0, width, height)
      const code = jsQR(image.data, width, height)
      if (code && found(code.data)) {
        stop()
        close()
        return
      }
    }
    window.setTimeout(tick, 150)
  }
  tick()
}
