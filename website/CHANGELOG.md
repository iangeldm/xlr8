# Changelog

Todos los cambios relevantes de este proyecto se documentan en este archivo.
El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- «Personalizable a tu espacio»: los 10 temas, colores, texto, interfaz, paneles y terminal, con vista previa a tamaño real y descarga del `config.json`.

### Changed

- Comparativa resumida: solo xlr8, Warp y VS Code, con cuatro métricas. En la portada es una sola tabla.
- Botones principales con texto e icono blancos, como en la aplicación.

### Fixed

- El `config.json` de la portada usaba claves que xlr8 no tiene (`colors`, `sidebar`). Ahora un test compara cada opción con el schema de la aplicación.

## [0.6.0] - 2026-12-30

### Added

- Comparativa medida de xlr8 con Windows Terminal, Alacritty, WezTerm, Warp y VS Code en la portada y en las docs, en inglés y español.
- Demo: menú de la aplicación, paneles movibles, panel Project, paleta (`Ctrl+P` y `Ctrl+Shift+P`), preparar y descartar hunks, y edición en el editor y en los diffs.

### Changed

- Portada, blog y docs con los colores, radios y tipografías de xlr8 v1.16.1.
- Las cifras de rendimiento salen de `src/config/benchmarks.json`, que genera `scripts/bench-web.mjs`.
- `preview.png` y `opengraph-image.png` nuevas.

### Fixed

- Accesibilidad: contraste, tamaño de los botones de la demo y nombre del enlace a GitHub.

### Added

- Notas de versión de `v1.16.1` en inglés y español, y docs de Source Control y de sus cifras.
- Notas de versión de `v1.16.0` en inglés y español, página de Extensiones y avisos en las docs de cada función opcional.
- Notas de versión de `v1.15.3` en inglés y español, y docs de los emojis en el editor.
- Notas de versión de `v1.15.2` en inglés y español, y docs de Windows-1252 y de los archivos que la IA no recibe.
- Notas de versión de `v1.15.1` en inglés y español, y docs de los diffs de `.env` en Remote y de la codificación al guardar.
- Notas de versión de `v1.14.0` en inglés y español, y docs del nuevo Stats, el input, el navegador, Files, SQL, los logos de los editores, las ventanas independientes, el renombrado en Files y las imágenes en los diffs.
- Notas de versión de `v1.12.0` en inglés y español y docs de los perfiles SSH; Remote marca las terminales SSH.

### Changed

- Firma «Developed by Verlun» en el pie, a la izquierda, debajo del logo. Licencias y titular a nombre de Verlun.
- Dependencias a su última versión exacta y acciones de CI fijadas por SHA.
- Las descargas apuntan a `v1.16.1`.

### Added

- Notas de versión de `v1.10.0` en inglés y español, y docs de alertas, `.env` tapados, ajuste de línea, transparencia, tamaños por zona, paneles unidos y de las secciones `code_editor`, `markdown`, `project` y `source_control` de `config.json`.
- Remote: menú **More**, `⇧Tab`, flechas que se repiten al mantenerlas, `.env` tapados y cierre de menús al tocar fuera.

### Changed

- Las descargas apuntan a `v1.10.0`.
- Remote: mismo diseño que el escritorio, con un solo gris y sin bordes; iconos de archivos y de interfaz de xlr8.

### Fixed

- Docs: el atajo de Source Control es `Ctrl+Shift+X` y varios valores por defecto no coincidían con la aplicación.

### Added

- Remote: historial y favoritos, vista **Blocks**, gesto para cambiar de terminal y `Alt+↑`/`Alt+↓` en la computadora.
- Remote: vistas **Files**, **Changes**, **Project** y **Web**, logos de las herramientas y desplazamiento y selección con el dedo.
- Notas de versión de `v1.9.0` en inglés y español y docs de las vistas nuevas.

### Changed

- Las descargas apuntan a `v1.9.0`.

### Added

- Notas de versión de `v1.8.0` en inglés y español y docs del buscador rápido, la pestaña **Project** y `{{env.NOMBRE}}`.

### Changed

- Las descargas apuntan a `v1.8.0`.

### Added

- Notas de versión de `v1.7.1` en inglés y español y docs del actualizador, del arrastre de archivos y de **Stop**/**Restart**.
- Remote: **Stop**, **Restart** y selección de texto.
- Remote: la app reconecta al volver de segundo plano o al cambiar de red.

### Added

- Remote: tecla **Enter** en la barra de teclas, botón para escribir directo en el terminal, barra inferior con iconos y diseño propio de escritorio con las sesiones al lado.
- Remote: fuentes propias para el terminal (Cascadia Mono y símbolos de Noto y DejaVu, con sus licencias en `public/fonts/`).

### Fixed

- Remote: cada terminal toma el tamaño de la pantalla que la mira, sin heredar la división del computador.
- Remote: recargar en un iPhone ya emparejado vuelve a la terminal, y la pantalla de instalación se puede saltar.
- Remote: el texto ya no sale gigante donde el navegador informa mal el tamaño del canvas.

### Changed

- Remote: interfaz con los colores, radios, botones y filas de la app: **New terminal** azul arriba de las sesiones, logos de cada herramienta y barra de estado con shell, carpeta y tamaño.
- Remote: copiar, pegar, refrescar y ajustar son iconos discretos; el terminal se dibuja con WebGL, sin cortes en bloques y líneas.

## [0.5.1] - 2026-12-10

### Added

- Notas de versión de `v1.1.0` en inglés y español (`src/content/blog/en/v1-1-0.md` y `src/content/blog/es/v1-1-0.md`).

### Changed

- Texto blanco en todos los botones y controles activos azules (`HeroSection.astro`, `ClosingSection.astro`, `TechStackSection.astro`, `ExportFlowDemo.tsx`, `ThemePlayground.tsx`, `terminal-demo/tokens.ts` y `starlight.css`) para mantener consistencia visual con **xlr8 v1.1.0**.
- `RELEASE_VERSION` actualizado a `1.1.0` en `src/config/release.ts`.

## [0.5.0] - 2026-12-10

### Added

- Demo interactiva del hero reconstruida sobre el diseño real de **xlr8 v1.0** (`src/features/landingpage/components/terminal-demo/`): barra superior con semáforos de macOS, panel **Sessions** con grupos, **mosaico** de ventanas (terminales, editor de código con pestañas y ventana de diff), línea de estado y panel de herramientas con **Source Control** (stage, commit con mensaje generado, sync y gráfico de commits), **Files** (árbol con iconos a color) y **Browser** conectado al servidor de `pnpm dev`.
- Sesiones simuladas de **Claude Code** (cabecera compacta con Clawd, herramientas `●`/`⎿`, diffs, `∴ Thought`, spinner e interrupción con `Esc`), **Codex CLI** y **pnpm dev** con salida de Next.js, `Ctrl+C` y peticiones `GET` desde el navegador integrado.
- Logos oficiales de herramientas (`public/brands/`) e iconos de archivos y carpetas generados con el script de xlr8 (`public/file-icons/`), con sus avisos de licencia.
- Notas de versión de `v0.17.0`, `v0.18.0`, `v0.19.0`, `v0.20.0`, `v0.20.1`, `v0.21.0`, `v0.22.0` y `v1.0.0` en español e inglés.

### Changed

- `SpeedSection.astro` muestra las métricas de `v1.0` (frame p99, latencia tecla a pantalla, binario y una lista breve de medidas) como datos de referencia reproducibles con `xlr8 --bench perf`, sin nombrar hardware concreto; el presupuesto por frame se compara con monitores de 144 Hz y 60 Hz.
- La página de documentación de rendimiento (`performance-and-benchmarks.mdx`, en y es) usa las cifras de `v0.21.0` y deja de citar una máquina de referencia.
- Texto de ayuda bajo la demo actualizado en `HeroSection.astro`.

### Removed

- `PerformanceSection.astro`, `PerformanceBenchmarks.tsx` y los datos `BENCHMARK_SUITES`, `DEMO_FILES`, `DEMO_DIFFS`, `QUICK_COMMANDS` y `KNOWN_COMMANDS` de `landing.ts`, que ya no se usaban.

## [0.4.0] - 2026-12-07

### Added

- Componente visual de cabecera para el blog (`src/features/blog/components/BlogHeaderVisual.astro`) y animaciones dedicadas (`src/features/blog/scripts/animations.ts`) integradas en `BlogOverviewSection.astro` y `BlogPostSection.astro`.
- Imagen de vista previa del sitio (`public/preview.png`) añadida al `README.md`.
- Precarga de fuentes locales WOFF2 (`rel="preload"`) en `Layout.astro` y Starlight, junto con cabeceras de caché inmutable para `/fonts/*` en `vercel.json`.
- Configuración de Starlight extraída a `src/config/starlight.ts` (`STARLIGHT_CONFIG` tipada con `StarlightUserConfig`), incluyendo el script de redirección automática de idioma.

### Changed

- Rediseño de `src/components/Footer.astro` con navegación ampliada y soporte completo de localización.
- Estrategia `font-display` actualizada en `src/styles/global.css` y `src/styles/starlight.css` para mejorar el rendimiento de carga tipográfica.
- Simplificación de `astro.config.mjs` delegando la configuración de Starlight a `src/config/starlight.ts`.

### Removed

- Archivos `.gitkeep` sin uso en `src/features/documentation/components/` y `src/features/landingpage/`.

## [0.3.0] - 2026-12-06

### Added

- Internacionalización completa (**i18n**) en inglés (ruta raíz) y español (`/es/`) para la landing page, la documentación en Starlight y el blog.
- Utilidades de localización (`src/libs/i18n.ts`), metadatos por idioma en `src/config/site.ts` (`SITE_I18N` y `getSiteLocaleMeta`) y diccionarios de Starlight (`src/content/i18n/en.json`, `src/content/i18n/es.json`).
- Selector de idioma en `Navbar.astro` y `StarlightLanguageSelect.astro`, además de redirección automática según idioma del navegador o zona horaria.
- Rutas localizadas (`/es/`, `/es/blog/`, `/es/blog/[slug]`, `/es/docs/...`), colección de blog dividida por idioma (`src/content/blog/en/` y `src/content/blog/es/`), documentación traducida en `src/content/docs/es/` y soporte multilingüe en `BaseHead.astro`, `seo.ts` y `sitemap.xml.ts`.

## [0.2.0] - 2026-12-06

### Added

- Landing page completa de **xlr8** con secciones dedicadas (`HeroSection`, `SpeedSection`, `HowItWorksSection`, `PerformanceSection`, `CustomizeSection`, `PortableSection`, `TechStackSection`, `WhyXlr8Section`, `ClosingSection`), datos centralizados (`src/features/landingpage/data/landing.ts`) y mosaico animado del logo (`HeroLogoMosaic.astro`).
- Islas interactivas con **Preact** (`TerminalDemo.tsx`, `FeatureShowcase.tsx`, `PerformanceBenchmarks.tsx`, `ThemePlayground.tsx`, `ExportFlowDemo.tsx`) y animaciones con **GSAP** (`src/features/landingpage/scripts/animations.ts`).
- Documentación oficial integrada con **Astro Starlight** (`@astrojs/starlight`), estilos en modo oscuro (`src/styles/starlight.css`) y overrides de componentes (`StarlightSiteTitle.astro`, `StarlightThemeProvider.astro`, `StarlightThemeSelect.astro`).
- Sección de blog / notas de versión (`src/features/blog/`, `src/pages/blog/`) con entradas de `v0.1.0` a `v0.16.0` y enrutamiento dinámico.
- Navegación global (`Navbar.astro`), pie de página (`Footer.astro`) y fuentes locales Geist (`Geist-Variable.woff2`, `GeistMono-Variable.woff2`, `GeistPixel-Square.woff2`).

### Fixed

- Reordenamiento de `INITIAL_TABS` en `TerminalDemo.tsx` para mantener una estructura consistente de pestañas.

## [0.1.0] - 2026-12-06

### Added

- Estructura base del proyecto Astro con TypeScript estricto y alias `@/*`.
- Arquitectura modular por features en `src/features/landingpage/` y `src/features/documentation/` con separación estricta entre `components/` y `sections/`, documentada en `AGENTS.md`.
- Utilidades globales de cliente en `src/libs/` (`dom.ts` con `$`, `$opt`, `$$`, eventos y observers; `clipboard.ts`; `storage.ts`).
- Tailwind CSS 4 integrado vía `@tailwindcss/vite`.
- Prettier (con plugins de Astro, orden de imports y Tailwind) y ESLint plano (`eslint.config.mjs`).
- Workflow de GitHub Actions (`.github/workflows/ci.yml`) con verificación paralela de `check`, `eslint`, `prettier:check` y `build`.
- Configuración centralizada de identidad y SEO (`src/config/site.ts`), `BaseHead.astro`, `JsonLd.astro`, `src/libs/seo.ts`, `manifest.webmanifest`, `robots.txt` y `sitemap.xml`.
- Recursos públicos de marca de **xlr8** (`icon.svg`, favicons, `brand/logo.png`, `opengraph-image.png`).
- Documentación y archivos del repositorio (`README.md`, `AGENTS.md`, `LICENSE`, `LICENSE-CONTENT.md`, `CONTRIBUTING.md`, `SECURITY.md`, `.editorconfig`, `.env.example`).
