# SPEC 44 — Rediseño web y benchmarks comparativos

> **Estado:** Implementado  
> **Tipo:** Funcionalidad  
> **Tamaño:** Grande  
> **Versión actual:** web v0.5.1 (aplicación v1.16.1)  
> **Versión objetivo:** web v0.6.0 (la aplicación no cambia de versión)  
> **Depende de:** SPEC 39 (paleta actual y barra superior), SPEC 43 (Source Control al instante y cifras de v1.16.1)  
> **Dependencias nuevas:** —  
> **Rama:** —  
> **Creada:** 2026-12-29  
> **Aprobada:** 2026-12-29  
> **Implementada:** 2026-12-30  
> **Plan:** [SPEC-PLAN](../docs/SPEC-PLAN.md)  
> **Objetivo:** La web se ve como xlr8 v1.16.1, su demo se comporta como la aplicación y publica una comparativa medida en un mismo equipo frente a Windows Terminal, Alacritty, WezTerm, Warp y VS Code.

---

## Por qué

- **La demo es vieja.** `TerminalDemo.tsx` imita la v0.21: cuatro botones a la derecha de la barra superior, líneas entre paneles y sin Project, paleta ni botones por hunk.
- **Los colores son viejos.** `global.css` y `starlight.css` usan la paleta de v0.16 (`#519afd`, `#262626`, `#121212`). La aplicación usa `#61a4ff`, `#202020` y un solo gris, `#0e0e0e`.
- **Las cifras son viejas.** La portada publica un binario de 15,5 MiB y un p99 de 1,74 ms, de v0.21. El ejecutable publicado de v1.16.1 ocupa 46.108.672 B (44,0 MiB).
- **La comparativa no compara lo mismo.** `scripts/bench-compare.ps1` mide en xlr8 el primer fotograma y en las demás el momento en que la shell escribe un archivo. Solo tiene datos de Windows Terminal, contra v1.0.0.

---

## Alcance

**Incluye**

- Demo del hero con la interfaz principal de v1.16.1, interactiva.
- Paleta, superficies, bordes, radios, controles y tarjetas de la landing, el blog y la documentación, con el lenguaje de la aplicación.
- `scripts/bench-compare.ps1` rehecho: el mismo método para los seis programas.
- Medición en la máquina de referencia y su informe en `docs/bench/`.
- Sección de benchmarks en la portada, tabla completa en la documentación, `docs/PERFORMANCE.md` y README.
- Inglés y español con el mismo contenido.
- `public/preview.png` y `public/opengraph-image.png` nuevas.

**No incluye**

- Cambios en el código Rust ni funciones nuevas de la aplicación.
- Ghostty y Kitty en las tablas. No tienen versión oficial para Windows; se dice en una nota.
- Mediciones en Linux o macOS.
- Comparar latencia de tecla y tiempo por fotograma. No se pueden medir por dentro en las demás: se publican solo las de xlr8, en un bloque aparte.
- Cifras publicadas por terceros. Son de otros equipos y de versiones de 2022 a 2024.
- Tema claro de la web. La demo conserva su interruptor claro/oscuro.
- La web app Remote (`src/features/remote/`, `/remote`). Ya sigue el tema de la aplicación.
- Textos de las notas de versión ya publicadas, aunque citen colores o cifras antiguas.
- Pantallas de SQL, cliente de APIs, SSH, Remote y Extensions en la demo. Solo aparecen por su nombre en el menú y la paleta.
- `HowItWorksSection`, `WhyXlr8Section`, `TechStackSection`, `FeatureShowcase.tsx` y `data/landing.ts`. Ninguna página los usa: ni se rediseñan ni se borran.
- Cambiar el orden o la composición de las secciones de la landing.

---

## Contexto del proyecto

- **Páginas:** `src/pages/index.astro` y `src/pages/es/index.astro` montan Hero, Speed, Customize, Portable y Closing, de `src/features/landingpage/sections/`.
- **Demo:** `src/features/landingpage/components/TerminalDemo.tsx` y `terminal-demo/`. Preact, con `client:load`.
- **Estilos:** `src/styles/global.css` (landing y blog) y `src/styles/starlight.css` (documentación). Hay colores escritos a mano en Navbar, Footer, blog, `ThemePlayground.tsx` y `ExportFlowDemo.tsx`.
- **Reglas de la web:** `website/AGENTS.md`. Las páginas solo importan secciones. En scripts de cliente se usa `@/libs/dom`, nunca `document.querySelector`. Preact, nunca React.
- **Fuente de verdad visual:** `docs/design.md`, `assets/themes/xlr8-dark.json`, `assets/themes/xlr8-light.json`, `src/ui/design.rs`, `src/app/app_menu.rs` y `docs/source-control.md`.
- **Medir:** `scripts/bench-compare.ps1`, `scripts/bench-release.ps1`, `docs/bench/v1.16.1.json` y `src/usage.rs` (GPU por proceso con los contadores de Windows).
- **CI:** `.github/workflows/website-ci.yml` ejecuta `check`, `eslint`, `prettier:check` y `build`.
- Código y commits en inglés. Las ventanas de prueba van en la pantalla principal, la izquierda.

---

## Solución técnica

### 1. Medir lo mismo en los seis programas

**Programas**

| Programa | Versión | Cómo se obtiene |
| --- | --- | --- |
| xlr8 | 1.16.1 | El instalado: `C:\Program Files\xlr8\xlr8.exe` |
| Windows Terminal | 1.25.3551.0 | Zip oficial de GitHub, en modo portable (archivo `.portable`) |
| Alacritty | 0.17.0 | Ejecutable portable oficial |
| WezTerm | 20240203-110809-5046fc22, la última estable | Zip oficial |
| VS Code | 1.151.1 | Zip oficial, con carpeta `data` (modo portable) |
| Warp | 0.2026.12.16.08.18 | `winget install Warp.Warp`, porque no tiene portable |

- Son las versiones de winget del 2026-12-29. Si al medir hay otra, se usa la nueva y se publica esa.
- Se descargan solo de la web o el GitHub de cada proyecto, a `%TEMP%\xlr8-compare\apps\`. Se comprueba el SHA-256 con el del manifiesto de winget cuando el archivo es el mismo, o con el que publique el proyecto. Si no hay ninguno, el informe lo dice.
- Warp se usa sin cuenta, con «Skip». Este paso lo hace una persona la primera vez.
- Al terminar se borra la carpeta y se desinstala Warp. No se toca nada que ya estuviera en el equipo.

**Condiciones iguales**

- Perfil limpio y valores de fábrica en todos. Solo se configura lo necesario para lanzar la sonda y pedir 120 × 30 celdas.
- La shell es PowerShell 7 con `-NoLogo -NoProfile`. Warp no admite `cmd.exe`.
- VS Code se abre con una carpeta vacía y el terminal integrado visible, sin extensiones añadidas.
- Una ventana y una pestaña, en la pantalla principal y con el foco.
- Un solo programa medido a la vez. Tres rondas, con el orden rotado en cada una. Se publican mediana, mínimo y máximo.
- El tamaño real de la rejilla se guarda y se publica: en Warp y VS Code no se puede fijar.

**Cómo se lanza la sonda en cada uno**

| Programa | Lanzamiento |
| --- | --- |
| xlr8 | `--profile Bench`, con ese perfil en un `config.json` temporal (`APPDATA` y `LOCALAPPDATA` propios), `integration: "off"` y `session.restore: false` |
| Windows Terminal | `WindowsTerminal.exe -w new pwsh …` |
| Alacritty | `--config-file` temporal y `-e pwsh …` |
| WezTerm | `--config-file` temporal y `start --always-new-process -- pwsh …` |
| Warp | Tab Config `xlr8_bench.toml` en `%APPDATA%\warp\Warp\data\tab_configs\`, abierto con `warp://tab_config/xlr8_bench?new_window=true` |
| VS Code | `tasks.json` con `runOn: "folderOpen"`, y `task.allowAutomaticTasks: "on"` y `security.workspace.trust.enabled: false` en su perfil portable |

**La sonda** es `scripts/bench-probe.ps1` (nuevo) y corre dentro de cada terminal:

1. Escribe `started.json` con la hora en ticks UTC y el tamaño de la rejilla.
2. Espera el archivo `go`.
3. Ejecuta `cmd /c type` sobre `%TEMP%\xlr8-bench-100mb.txt` y escribe los segundos en `dump.json`.
4. Espera el archivo `end` y sale.

El archivo de 100 MB es el de `xlr8 --bench` (100.000.000 B). Si falta o tiene otro tamaño, el script lo genera con ese comando antes de medir.

**Métricas**

| Clave | Qué es | Unidad |
| --- | --- | --- |
| `startup_ms` | Del lanzamiento a la primera línea de la sonda. Incluye arrancar PowerShell, igual para todos | ms |
| `idle_memory_bytes` | Memoria privada en uso (Working Set - Private) tras 10 s de calma | MiB |
| `idle_cpu_pct` | Tiempo de CPU durante 30 s en reposo | % de un núcleo |
| `idle_gpu_pct` | Media del motor 3D durante esos 30 s | % |
| `dump_seconds` | 100 MB de texto con color | s |
| `dump_cpu_seconds` | Tiempo de CPU durante el volcado | s |
| `dump_gpu_pct` | Media del motor 3D durante el volcado | % |
| `dump_memory_peak_bytes` | Máximo de memoria privada en uso, muestreado cada 500 ms | MiB |
| `install_bytes` | Tamaño de la carpeta del programa, sin su perfil | MiB |

- Todas se suman sobre el árbol de procesos del programa, con su `conhost` u `OpenConsole`. Se excluyen la sonda y sus hijos. El árbol se vuelve a leer en cada muestra.
- Se usa memoria privada porque sumar el RSS cuenta varias veces lo compartido y perjudica a VS Code y Warp. Por eso la cifra no coincide con los 128 MB de RSS de la SPEC 43; se explica en la nota.
- En todas, menos es mejor.

**Seguridad del script**

- Si al empezar Alacritty, WezTerm, Warp o VS Code ya están abiertos, se detiene y dice cuál. No cierra nada ajeno. xlr8 y Windows Terminal pueden estar abiertos: el medido se identifica por el PID de su lanzamiento y por la ruta de su ejecutable.
- Solo termina procesos del árbol que lanzó él.
- Un programa que no arranca en 60 s o no acaba el volcado en 600 s queda con `null` y su motivo. Los demás siguen.
- `-Quick` hace una ronda con 10 MB, 5 s de reposo y sin guardar. Sirve para probar antes de la medición larga, que dura alrededor de una hora por el volcado.

### 2. De la medición a la web, sin copiar cifras a mano

- `bench-compare.ps1` guarda `docs/bench/compare-v1.16.1.json`.
- Al informe de v1.16.1 le falta el volcado. Se añade con `bench-release.ps1 -Kinds throughput -SaveAs 1.16.1` y el ejecutable publicado, que conserva las demás cifras.
- `scripts/bench-web.mjs` (nuevo, Node sin dependencias) reúne los dos en `website/src/config/benchmarks.json`. Con `--check` no escribe: falla si el archivo de la web no coincide con los de `docs/bench/`.
- La copia existe porque Vercel compila `website/` por separado.
- `src/libs/benchmarks.ts` (nuevo) tiene los tipos, el formato por idioma y el orden. Los componentes no escriben ninguna cifra.

### 3. Sección de benchmarks

`SpeedSection.astro` conserva su sitio, sus `id` (`speed`, `velocidad`) y su titular. De arriba abajo:

1. **Titular y texto.** El texto actual promete «abre al instante» y «zero CPU», que las medidas no respaldan. Pasa a ser:
   - en: «No Electron, no Chromium. xlr8 draws only what changed, on the GPU, and stays quiet when you aren't typing.»
   - es: «Sin Electron ni Chromium. xlr8 dibuja con la GPU solo lo que cambió y se queda quieta cuando no escribes.»
2. **Comparativa.** Un grupo por métrica, con las nueve de la tabla. Tres columnas desde 1024 px, dos desde 640 px y una por debajo. Cada grupo tiene:
   - nombre, unidad y «Lower is better» / «Menos es mejor»;
   - seis filas con nombre, barra y cifra, de mejor a peor. VS Code lleva la etiqueta «editor»;
   - barra desde cero, proporcional al valor. xlr8 en azul y las demás en gris;
   - «Best» / «Mejor» en la primera fila, sea de quien sea. Si dos rangos (mínimo a máximo) se solapan con el mejor, las dos llevan la marca;
   - un `null` se muestra como «No data» / «Sin datos», al final y sin barra.
3. **Solo xlr8.** Seis cifras con el título «Measured inside xlr8» / «Medido dentro de xlr8» y la aclaración de que las demás no permiten medirlo:

   | Cifra | Clave en `v1.16.1.json` |
   | --- | --- |
   | Tecla a pantalla en el editor, media y p99 | `typing.key_to_present_editor_ms_mean` y `_p99` |
   | p99 por fotograma en el volcado de 100 MB | `throughput.frame_p99_ms` |
   | Primer fotograma | `perf.first_frame_ms` |
   | Abrir un archivo de 10.000 líneas | `files.open_10k_lines_ms` |
   | Primeras filas de un repo de 50.000 archivos | `files.tree_first_rows_ms` |
   | Preparar un archivo, confirmado por git (p95) | `scm.actions.stage_file.settled_p95_ms` |

4. **Cómo se midió.** Equipo, sistema, fecha, versiones, rondas y la nota de Ghostty y Kitty, con enlace a la página de documentación.

Se elimina la barra de presupuesto de fotograma. Las cifras son texto en el HTML: se leen sin JavaScript. Con `prefers-reduced-motion` no hay animación.

La documentación (`performance-and-benchmarks.mdx`, en y es) muestra una tabla con mediana y rango de cada programa mediante `src/components/BenchmarkTable.astro` (nuevo), y explica el método y el comando. Sus cifras de v0.21 se sustituyen por las de v1.16.1.

### 4. Colores y formas

| Token de `global.css` | Hoy | Nuevo |
| --- | --- | --- |
| `--color-xlr8-bg`, `--color-xlr8-surface` | `#000000`, `#0a0a0a` | `#000000`, `#000000` |
| `--color-xlr8-elevated`, `-overlay`, `-hover`, `-accent-soft` | `#121212`, `#171717`, `#1c1c1c`, `#1c1c1c` | `#0e0e0e` |
| `--color-xlr8-border`, `-border-strong` | `#262626`, `#383838` | `#202020` |
| `--color-xlr8-blue`, `-accent` | `#519afd` | `#61a4ff` |
| `--color-xlr8-accent-hover` | `#6aa9fe` | `#7db4ff` |
| `--color-xlr8-on-accent` | — | `#000000` (nuevo) |
| `--color-xlr8-fg`, `-fg-strong` | `#e5e5e5`, `#ffffff` | `#f5f5f5` |
| `--color-xlr8-muted` | `#ababab` | `#a3a3a3` |
| `--color-xlr8-dim` | `#737373` | `#8f8f8f` (el anterior no llega a 4,5:1) |
| Selección de texto | `#3d3d3d` | `#1d314d` |

`starlight.css` usa los mismos valores. Los colores de estado no cambian. Los colores escritos a mano pasan a tokens.

Reglas, tomadas de `docs/design.md`:

- **Superficies.** Lo que destaca se rellena con `#0e0e0e`. No lleva borde ni sombra.
- **Líneas permitidas.** El marco de la demo y de las ventanas de `ThemePlayground`, las filas de tablas y la línea bajo la cabecera de la documentación. Desaparecen las demás, incluidas las que separan secciones: las separa el espacio.
- **Radios.** 4 px en etiquetas y teclas, 6 px en botones, campos, filas y pestañas, 10 px en tarjetas y ventanas. Ya no hay botones en forma de píldora.
- **Botones.** Primario: azul con texto negro. Secundario: relleno `#0e0e0e`. Al pasar el puntero, el secundario usa `#202020`.
- **Seleccionado.** Relleno `#0e0e0e`, sin borde azul ni tinte.
- **Foco.** Anillo azul de 2 px, solo con teclado, como hoy.
- **Tipografía.** Geist, Geist Mono y Geist Pixel siguen en los mismos sitios y archivos.

### 5. Demo del hero

**Tokens.** `tokens.ts` toma los valores de los dos temas de `assets/themes/`, incluido `terminal_foreground`. Dentro de la demo, el texto sobre azul es blanco, como en la aplicación.

**Qué cambia**

| Zona | v1.16.1 |
| --- | --- |
| Barra superior | 40 px. Botones de macOS, `xlr8`, `/` y lo que está en uso. Con Sessions cerrado, las pestañas. A la derecha no queda nada |
| Menú `xlr8` | Las entradas y el orden de `app_menu.rs`, con icono, atajo y marca en los paneles abiertos |
| Sessions | Filas de 52 px con logo, título y rama. De cada sesión cuelgan sus archivos y diffs, con guías. Clic derecho: mover y cerrar el panel |
| Herramientas | Pestañas Files, Source Control, Project y Browser, solo con icono. Sin líneas entre paneles |
| Source Control | Stage, unstage, discard y commit se ven al instante. Gráfico y Sync Changes como hoy |
| Diff | **Stage** y **Discard** en cada hunk de Unstaged, y **Unstage** en Staged. El hunk pulsado se atenúa y pasa a su sección. En Unstaged, el lado nuevo se edita |
| Editor | Se puede escribir en el archivo abierto. Los cambios viven en la página y se pierden al recargar |
| Project | Alerts, Commands, Tasks, Ports y Environment, plegables. Una tarea se ejecuta en un bloque de la terminal. Los valores de Environment salen tapados |
| Paleta | `Ctrl+P` busca archivos y `Ctrl+Shift+P`, acciones, solo con el foco dentro de la demo. También se abre desde el menú |
| Barra de estado | Logo y perfil, carpeta y git, sobre negro y sin línea |
| Stats y Settings | Se conservan con el estilo nuevo. Se abren desde el menú |

- SQL, API, SSH, Remote y Extensions aparecen en la paleta o el menú. Al elegirlos sale un aviso, «Available in the app» / «Disponible en la aplicación», con enlace a su página de documentación.
- En el menú, **About xlr8** muestra un aviso con la versión, **Check for Updates** dice «xlr8 is up to date», **Documentation** abre `/docs` y **Exit xlr8** cierra la ventana de la demo, que se puede reabrir como hoy.
- Se conservan las sesiones de Claude Code, Codex y PowerShell, los grupos, el navegador y el redimensionado.
- Las etiquetas de la interfaz de xlr8 van en inglés en los dos idiomas, porque la aplicación está en inglés. Los `aria-label` y las explicaciones se traducen.
- Los datos de ejemplo dejan de citar v0.16, v0.21 y cifras viejas. La rama pasa a ser `feat/web`. Las cifras de xlr8 salen de `benchmarks.json`.
- Editor y diff usan un `textarea` transparente sobre el código coloreado. No se añade ningún editor de terceros.
- La paleta y Project se cargan con `import()` al abrirlos.
- Por debajo de 768 px los paneles laterales siguen ocultos. El menú `xlr8` abre cada panel a ancho completo, con botón para volver.

---

## Datos

```ts
// website/src/libs/benchmarks.ts
type AppId = "xlr8" | "windows-terminal" | "alacritty" | "wezterm" | "warp" | "vscode"

interface Figure { median: number; min: number; max: number; runs: number }

interface Benchmarks {
  compare: {
    date: string // YYYY-MM-DD
    machine: { cpu: string; ram_gb: number; gpu: string; driver: string; display: string; os: string }
    rounds: number
    apps: Record<AppId, {
      version: string
      grid: string // "120x30"
      figures: Record<string, Figure | null> // the keys of the metrics table
      note: string | null // why a figure is null
    }>
  }
  release: { version: string; date: string; figures: Record<string, Figure> }
}
```

`machine` no lleva el nombre del equipo ni del usuario. Ninguna ruta entra en el informe.

---

## Plan de implementación

En los pasos que tocan `website/`: `pnpm sync`, `pnpm check`, `pnpm eslint`, `pnpm prettier:check` y `pnpm build`. Los que solo tocan `scripts/` o `docs/` no necesitan `cargo`.

- [x] **Paso 1: Comparador con el mismo método para todos**
  - Archivos: `scripts/bench-compare.ps1`, `scripts/bench-probe.ps1` (nuevo).
  - Hacer: el punto 1, con `-Apps <carpeta>`, `-Rounds`, `-Quick` y `-OutJson`. Preparar los programas y probar cada uno. Antes, guardar fuera del repositorio las capturas y el Lighthouse de la web actual, para los pasos 5 y 10.
  - Comprobar: `.\scripts\bench-compare.ps1 -Quick` da las nueve métricas en los seis programas, o un motivo.
  - Cubre: AC-1, AC-2
  - Commit: `feat(bench): measure every terminal in the same way`

- [x] **Paso 2: Medir y publicar el informe**
  - Archivos: `docs/bench/compare-v1.16.1.json` (nuevo), `docs/bench/v1.16.1.json`, `docs/PERFORMANCE.md`, `README.md`.
  - Hacer: medición de tres rondas con el equipo libre, y el volcado que falta en v1.16.1. Sección «Terminal comparison (v1.16.1)» con método, equipo, versiones, tabla completa y lectura de los resultados, también donde xlr8 pierde. La tabla del README se sustituye por la nueva. Quitar los programas al terminar.
  - Comprobar: cada cifra de las tablas está en los JSON.
  - Cubre: AC-1, AC-3, AC-4
  - Commit: `docs(performance): compare v1.16.1 with five other programs`

- [x] **Paso 3: Datos de la web**
  - Archivos: `scripts/bench-web.mjs` (nuevo), `website/src/config/benchmarks.json` (nuevo), `website/src/libs/benchmarks.ts` (nuevo).
  - Hacer: el punto 2.
  - Comprobar: `node scripts/bench-web.mjs --check` pasa, y falla al cambiar una cifra a mano.
  - Cubre: AC-5
  - Commit: `feat(website): take the benchmark figures from the reports`

- [x] **Paso 4: Tokens y piezas comunes**
  - Archivos: `website/src/styles/global.css`, `website/src/components/Navbar.astro`, `website/src/components/Footer.astro`.
  - Hacer: la tabla del punto 4, con `on-accent`, y sus reglas en la cabecera y el pie. `latestTag` del pie deja de tener `v0.16.0` como valor de reserva y usa `RELEASE_VERSION`.
  - Comprobar: portada y blog en 375, 768 y 1440 px, sin textos ilegibles.
  - Cubre: AC-6, AC-7
  - Commit: `style(website): use the palette of the app`

- [x] **Paso 5: Landing**
  - Archivos: `HeroSection.astro`, `HeroLogoMosaic.astro`, `CustomizeSection.astro`, `PortableSection.astro`, `ClosingSection.astro`, `ThemePlayground.tsx`, `ExportFlowDemo.tsx`, en `website/src/features/landingpage/`.
  - Hacer: las reglas del punto 4. El tema xlr8 Dark y el claro de `ThemePlayground` toman los colores de sus JSON. Textos, orden y animaciones no cambian.
  - Comprobar: comparar con las capturas del paso 1.
  - Cubre: AC-6, AC-7, AC-8
  - Commit: `style(website): draw the landing like the app`

- [x] **Paso 6: Blog y documentación**
  - Archivos: `website/src/styles/starlight.css`, `website/src/features/blog/`, `website/src/features/documentation/components/StarlightSiteTitle.astro`.
  - Hacer: los mismos valores y reglas. Barra lateral, buscador, bloques de código, avisos, tablas y paginación sin bordes, salvo las filas de las tablas.
  - Comprobar: una nota de versión, el índice del blog y tres páginas de documentación, en los dos idiomas.
  - Cubre: AC-6, AC-7, AC-8
  - Commit: `style(website): draw the blog and the docs like the app`

- [x] **Paso 7: Marco de la demo**
  - Archivos: `TerminalDemo.tsx`, `terminal-demo/tokens.ts`, `chrome.tsx`, `parts.tsx`, `icons.tsx`, `SessionsPanel.tsx`, `Mosaic.tsx`, `workspace.ts`, `commands.ts`, `ClaudeCodeSession.tsx`, y `terminal-demo/AppMenu.tsx` (nuevo).
  - Hacer: tokens, barra superior, menú `xlr8`, Sessions con sus archivos, mosaico, barra de estado, Stats, Settings, paneles en móvil y datos de ejemplo al día.
  - Comprobar: abrir y cerrar cada panel desde el menú con ratón y con teclado.
  - Cubre: AC-9, AC-10, AC-13, AC-15
  - Commit: `feat(website): give the demo the window of v1.16.1`

- [x] **Paso 8: Source Control, diff y editor de la demo**
  - Archivos: `terminal-demo/ToolsPanel.tsx`, `Mosaic.tsx`, `workspace.ts`, `syntax.tsx`, y `terminal-demo/CodeArea.tsx` (nuevo).
  - Hacer: los hunks pasan a ser datos de `Change`, cada uno preparado o no. Botones por hunk, edición en el diff y en el editor, y un ejemplo con dos hunks en `src/ui/design.rs`. Editar un archivo recalcula sus `+N −M`.
  - Comprobar: preparar un hunk, quitarlo, descartar otro, editar y hacer commit.
  - Cubre: AC-11, AC-12, AC-15
  - Commit: `feat(website): stage hunks and edit files in the demo`

- [x] **Paso 9: Project y paleta de la demo**
  - Archivos: `terminal-demo/ProjectPanel.tsx` (nuevo), `terminal-demo/Palette.tsx` (nuevo), `TerminalDemo.tsx`, `ToolsPanel.tsx`, `ShellSession.tsx`.
  - Hacer: las cinco secciones de Project, la paleta con sus dos modos, los avisos de lo que solo está en la aplicación y la carga con `import()`.
  - Comprobar: `Ctrl+P` fuera de la demo sigue abriendo la impresión del navegador.
  - Cubre: AC-10, AC-13, AC-14, AC-15
  - Commit: `feat(website): add Project and the palette to the demo`

- [x] **Paso 10: Sección de benchmarks y documentación**
  - Archivos: `website/src/features/landingpage/sections/SpeedSection.astro`, `website/src/features/landingpage/components/BenchmarkGroup.astro` (nuevo), `website/src/components/BenchmarkTable.astro` (nuevo), los dos `performance-and-benchmarks.mdx`.
  - Hacer: el punto 3. Buscar en las páginas publicadas las cifras de v0.21 y sustituirlas.
  - Comprobar: la sección sin JavaScript y con `prefers-reduced-motion`. Lighthouse de `/`, `/es`, `/blog` y `/docs`.
  - Cubre: AC-3, AC-4, AC-5, AC-14, AC-16, AC-17
  - Commit: `feat(website): compare xlr8 with other terminals and VS Code`

- [x] **Paso 11: Imágenes y revisión final**
  - Archivos: `website/public/preview.png`, `website/public/opengraph-image.png`, y los que corrija la revisión.
  - Hacer: imágenes nuevas desde la portada en inglés, la de Open Graph de 1200 × 630. Capturas de portada, blog, nota de versión y documentación en 375, 768 y 1440 px, en los dos idiomas, y corregir lo que se vea mal. Las capturas de revisión no se guardan en el repositorio.
  - Comprobar: la lista completa de criterios.
  - Cubre: AC-7, AC-8, AC-16, AC-17, AC-18
  - Commit: `docs(website): new preview images`

---

## Criterios de aceptación

- [x] **AC-1** (comando): `.\scripts\bench-compare.ps1` termina y su JSON tiene los seis programas, con versión, rejilla y las nueve métricas. Cada `null` tiene un motivo.
- [x] **AC-2** (manual): con Alacritty, WezTerm, Warp o VS Code ya abierto, el script se detiene, dice cuál es y no lo cierra.
- [x] **AC-3** (manual): equipo, sistema, versiones, fecha, rondas y comando aparecen en `docs/PERFORMANCE.md` y en las dos páginas de documentación.
- [x] **AC-4** (manual): la portada y las tablas enseñan las nueve métricas, también aquellas en las que xlr8 no es la mejor.
- [x] **AC-5** (comando): `node scripts/bench-web.mjs --check` termina sin errores, y `SpeedSection.astro` no contiene cifras de rendimiento escritas a mano.
- [x] **AC-6** (comando): `git grep -niE "519afd|6aa9fe|262626|383838|121212|1c1c1c" -- website/src` solo encuentra las notas de versión, los archivos sin uso nombrados en «No incluye» y los logos (`src/assets/xlr8-logo.svg` y los de marcas), que no se recolorean.
- [x] **AC-7** (manual): Geist, Geist Mono y Geist Pixel se cargan de `public/fonts/`, y `git diff` no muestra cambios en esos archivos ni en las reglas `@font-face`.
- [x] **AC-8** (manual): a 375 px no hay scroll horizontal en portada, blog, nota de versión ni documentación, en inglés ni en español.
- [x] **AC-9** (manual): la barra superior de la demo muestra `xlr8 / Claude Code` y su menú tiene las entradas de `app_menu.rs` en el mismo orden.
- [x] **AC-10** (manual): solo con teclado se abre el menú, se muestra Project, se abre un archivo desde la paleta y se cierra con `Esc`.
- [x] **AC-11** (manual): al preparar uno de los dos hunks de un archivo, ese pasa a Staged Changes y el otro sigue en Changes.
- [x] **AC-12** (manual): escribir en el editor o en un diff de Unstaged cambia el código y los `+N −M` de Source Control.
- [x] **AC-13** (manual): a 375 px, cada panel de la demo se abre a ancho completo desde el menú y se puede volver.
- [x] **AC-14** (comando): tras `pnpm build`, el JavaScript inicial de `TerminalDemo` pesa como máximo 40 KB con gzip. Hoy son 28,6 KB.
- [x] **AC-15** (manual): la demo no muestra errores en la consola del navegador después de usar todas sus zonas, en los dos temas.
- [x] **AC-16** (comando): Lighthouse en móvil da 100 en accesibilidad en `/blog` y `/docs`, y en `/` y `/es` los únicos fallos son de contraste dentro de la demo. El rendimiento de las cuatro no baja más de 3 puntos frente a la medida del paso 1, con la mediana de tres pasadas.
- [x] **AC-17** (manual): cada texto nuevo existe en inglés y en español, y las dos versiones enseñan las mismas secciones y cifras.
- [x] **AC-18** (comando): `pnpm sync`, `pnpm check`, `pnpm eslint`, `pnpm prettier:check`, `pnpm test` y `pnpm build` terminan sin errores, y `git diff` de la spec no toca `src/`, `Cargo.toml` ni `Cargo.lock` de la raíz.

---

## Casos límite y errores

| Caso | Resultado esperado |
| --- | --- |
| Un programa no se puede lanzar con la sonda | Sus métricas quedan en `null` con el motivo. La web dice «Sin datos». Si faltan todas las de un programa, la implementación se detiene y pregunta |
| Warp exige iniciar sesión | No se crea ninguna cuenta. Se trata como el caso anterior |
| El volcado pasa de 600 s | `null` y «más de 600 s» en la nota |
| Una medida varía más de un 25 % entre rondas | Se repiten las tres rondas de ese programa una vez. Se publica la segunda tanda con su rango |
| Un contador de GPU no existe para un proceso | `null`, no cero |
| xlr8 sale peor en varias métricas | Se publica igual. No se cambia el orden ni se quita la métrica |
| Dos programas empatan | Los dos llevan «Mejor» si sus rangos se solapan |
| Navegador sin JavaScript | Se leen el hero, las cifras y las tablas. La demo muestra su primer estado |
| Atajo de la demo con el foco fuera | Lo recibe el navegador |
| Se descartan todos los cambios de la demo | Source Control queda vacío y ofrece Sync Changes |

---

## Seguridad y privacidad

- Los programas se descargan solo de sus fuentes oficiales, con comprobación de SHA-256.
- Se usan perfiles temporales: no se leen ni se cambian los ajustes, sesiones o historial del usuario.
- El informe no lleva rutas, nombre de equipo ni de usuario.
- Los valores de Environment de la demo son inventados y evidentes, como `sk-demo-0000`.
- La web no añade peticiones a terceros ni analítica.

---

## Decisiones

- **Elegido:** medir los seis programas en el mismo equipo. Lo autorizó el propietario, con instalación temporal.
- **Rechazado:** usar cifras publicadas. Se buscaron: las de Chad Austin (2024) son de Windows 10 y otro equipo, las de Warp son de 2022 y de VS Code no se encontraron cifras completas en Windows.
- **Rechazado:** el port comunitario de Ghostty. No está firmado y no representa al oficial.
- **Elegido:** comparar solo lo que se mide igual desde fuera. El arranque entra porque la sonda lo mide igual en los seis; no es el primer fotograma.
- **Rechazado:** un medidor externo de latencia con captura de pantalla.
- **Elegido:** enseñar todas las métricas en la portada, también las perdidas.
- **Elegido:** WezTerm estable, aunque sea de 2024. Es la que instala un usuario; la fecha se ve en la versión.
- **Elegido:** texto negro sobre el azul en la web. El blanco da 2,5:1 y no cumple WCAG AA. La demo conserva el blanco por fidelidad.
- **Elegido:** conservar los botones de ventana de macOS en la demo, como hoy.
- **Elegido:** web v0.6.0 sin publicar una versión de la aplicación. No cambia el binario.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Warp o VS Code no arrancan la sonda sin intervención | Se prueba en el paso 1 con `-Quick`, antes de la medición larga |
| Un proceso ajeno altera las cifras | Equipo libre, tres rondas con orden rotado y rango publicado |
| Los árboles de procesos dejan fuera un proceso de Warp o VS Code | Se compara una vez con el Administrador de tareas en el paso 1 |
| Quitar bordes deja la documentación sin jerarquía | Revisión con capturas en el paso 6. Se separa con espacio y relleno antes que con líneas |
| La demo crece y retrasa la portada | Límite de 40 KB y carga diferida de Project y la paleta |
| Las cifras envejecen con cada versión | La fecha y la versión se ven junto a las cifras, y `bench-web.mjs` las actualiza |

---

## Reglas de commits

- Un commit por paso, solo cuando pasan sus comprobaciones. El siguiente no empieza antes.
- Conventional Commits, en inglés, directamente en `main`.
- Mensajes limpios sobre el cambio. Sin coautores, sin «Generated with» y sin nombres de herramientas o modelos de IA.

---

## Historial

- 2026-12-29: creada.
- 2026-12-29: aprobada.
- 2026-12-29: paso 1. Diferencias que no cambian el resultado: cada programa se abre una vez antes de medir, sin contar; un porcentaje solo se repite si varía más de un 25 % y más de 0,5 puntos; en VS Code se ajustan también `terminal.integrated.hideOnStartup` y `enablePersistentSessions`, para que haya un solo terminal; en Warp se apaga `restore_session` durante la medición. Warp abre siempre una pestaña vacía propia junto a la de la sonda, y no se puede evitar: sus dos shells cuentan y se explica en la nota. `-Only` elige programas.
- 2026-12-29: paso 2. Se midió tres veces. Las dos primeras no se publican: el portátil estaba en su modo silencioso y cambiaba de velocidad, y la segunda se cortó cuando algo vació `%TEMP%` y borró los programas. Se publica la tercera, en modo rendimiento y decidida antes de ver sus cifras. La velocidad siguió cambiando, y el informe lo dice. `bench-compare.ps1` cambia en este paso: las repeticiones también rotan entre programas, el registro anota la velocidad del procesador y un programa que no abre queda con su motivo.
- 2026-12-30: paso 8. La demo guarda de cada archivo su texto en el último commit, en el índice y en disco; los cambios, las insignias y los `+N −M` se calculan de ahí, en vez de tener una lista escrita. `design.rs` tiene unas líneas más para que sus dos hunks queden separados.
- 2026-12-30: paso 9. Al cargar Project y la paleta aparte, el código propio de la demo queda en varios archivos: su peso inicial es la suma de todos, 38,2 KB.
- 2026-12-30: paso 10. La tabla de presupuestos de v0.21.0 de la documentación se retira: las medidas que siguen existiendo en v1.16.1 pasan a la tabla nueva, y las que no se volvieron a medir (carga de `config.json`, recarga, snapshot de sesión, búsqueda y otras) ya no se publican. También se quitan «0 % de CPU en reposo» de la portada de la documentación y «35 ms» de `ThemePlayground`. Los `h3` de la documentación salían más grandes que los `h2` y se corrigen.
- 2026-12-30: paso 11. `preview.png` conserva su marco y su fondo. Los botones de la ventana de la demo se separan un poco más que en la aplicación (24 px entre centros), porque con menos no cumplen el tamaño mínimo para el dedo. Lighthouse se mide sin la redirección por idioma, que con el navegador en español cambiaba de página a media carga y daba cifras al azar en las dos versiones.
- 2026-12-30: revisión final. Se corrigen los fallos encontrados: la paleta se quedaba con el texto anterior o abierta sin foco al pasar a Quick Open, el botón `xlr8` no cerraba su menú, `git status` contradecía a Source Control, el foco se perdía al cerrar avisos y menús, y `bench-compare.ps1` podía guardar una comparativa incompleta o no ver un Alacritty portable abierto. Se probó a hidratar la demo con `client:idle` y se descartó: en un equipo lento tardaba más de 10 s en responder, y sin ello la portada rinde igual que antes. El peso de la demo (AC-14) cuenta sus archivos propios, como la cifra de partida: no incluye Preact ni `file-icons`, que ya eran compartidos.
- 2026-12-30: criterios comprobados. AC-2 se probó con procesos que solo llevaban el nombre de cada programa. AC-6 encuentra además `#383838` en `tokens.ts`: es el color de texto de `xlr8-light.json`, no el borde antiguo. AC-16 compara con la web anterior medida de nuevo en la misma sesión, alternando las dos, y no con las cifras del paso 1: la misma versión da entre 57 y 95 según el momento. Con seis pasadas, la portada da 80,5 (antes 77,5) y el blog 95 (antes 84,5); con tres, `/es` da 67 (antes 66) y la documentación 100 (antes 100).
- 2026-12-30: implementada.
