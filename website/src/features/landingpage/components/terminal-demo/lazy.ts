import type { ComponentType } from "preact"
import { useEffect, useState } from "preact/hooks"

/** The default component of a module, loaded the first time it is `wanted`. */
export function useLazy<P>(
  load: () => Promise<{ default: ComponentType<P> }>,
  wanted: boolean
): ComponentType<P> | null {
  const [component, setComponent] = useState<ComponentType<P> | null>(null)
  useEffect(() => {
    if (wanted && !component)
      void load().then((module) => setComponent(() => module.default))
  }, [wanted])
  return component
}
