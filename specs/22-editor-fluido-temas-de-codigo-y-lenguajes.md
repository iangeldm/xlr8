# SPEC 22 — Editor fluido: temas de código, nuevo aspecto, plegado y más lenguajes

> **Estado:** Implementado
> **Depende de:** SPEC 04 (configuración y temas), SPEC 10 (centro de configuración), SPEC 13 (visor de código), SPEC 18 (editor de código e iconos), SPEC 19 (diagnósticos y autocompletado), SPEC 20 (rendimiento)
> **Fecha:** 2026-12-13
> **Versión:** v1.2.0
> **Objetivo:** Hacer del editor de Files un sitio cómodo para programar a mano, con temas de código populares que respetan el modo claro/oscuro, interlineado y gutter más legibles, guías de indentación, plegado, pareja de corchetes, popup de autocompletado opaco, menús contextuales instantáneos y soporte de `.astro`, `.mdx`, `.prisma` y más archivos web.

## Por qué existe esta spec

El usuario quiere programar a mano dentro de xlr8 sin echar de menos un editor externo.
Hoy el código se ve apretado y siempre sobre el fondo negro de la terminal.
El popup de `Ctrl+Space` parece transparente, el clic derecho tarda en mostrar el menú y `.astro` (el lenguaje que más usa) sale como texto plano.

La petición original incluía también un visor de imágenes y PDF y la vista previa de Markdown.
Se dividió en tres specs para que cada release sea verificable:

- **SPEC 22 (esta):** editor fluido y visual, temas de código y lenguajes.
- **SPEC 23:** visor de imágenes y PDF con panel de detalles.
- **SPEC 24:** vista previa de Markdown con `Ctrl+Shift+V`.

Prioridad de xlr8: nada de esto puede empeorar la latencia ni el consumo.
Todo cálculo nuevo por documento (plegado, gramáticas) corre fuera del hilo de UI.
Lo que se pinta (guías, chevrons, pareja de corchetes) se limita a las líneas visibles.
En reposo no hay trabajo nuevo y la CPU se queda en 0 %.

### Causas ya identificadas

- **Popup transparente:** `UiDrawList` pinta todos los rectángulos de una capa antes que sus glifos. `render_completion_popup` (`src/ui/viewer/complete.rs`) dibuja su superficie en la misma capa que el código, así que los glifos del código quedan encima del fondo del popup. El selector de ramas de Source Control (`src/ui/scm/branch_picker.rs`) llama a `out.finish_layer()` antes de su superficie y usa `Elevation::Overlay`. Por eso se ve opaco.
- **Gramáticas:** `two-face` incluye Svelte, Vue y GraphQL, pero no Astro, MDX ni Prisma.
- **Menú contextual lento:** construir el menú (`open_row_menu`, `open_viewer_menu`) no hace E/S. La hipótesis es que abrirlo no pide un repintado inmediato y el menú solo aparece con el siguiente evento. El paso 1 lo mide antes de corregir.
  - **Causa confirmada (paso 1):** `about_to_wait` calculaba el siguiente frame de animación como `now + frame_interval` en cada vuelta, así que el plazo nunca vencía. El menú se pintaba con alfa 0 (fundido de entrada) y solo aparecía con el siguiente evento o parpadeo del cursor. Los tooltips, las animaciones de toasts y el spinner de Source Control tenían el mismo fallo.
  - **Corrección:** los plazos cuentan desde el último frame presentado; los menús contextuales se muestran sin fundido de entrada y piden repintado inmediato; los editores externos se detectan una vez tras el primer frame.

## Alcance

**Dentro:**

- **Popup de autocompletado opaco** (`src/ui/viewer/complete.rs`):
  - Antes de su superficie, el popup cierra la capa actual con `finish_layer()` y usa `Elevation::Overlay` (el mismo fondo `surface_overlay` y el mismo borde que el selector de ramas de Source Control).
  - Se aplica la misma corrección a toda superficie flotante pintada encima del código del editor: el tooltip de diagnósticos (SPEC 19) y la barra de búsqueda si comparte capa con el texto.

- **Menús contextuales instantáneos** (`src/app.rs`, `src/app/files_ui.rs`, `src/app/viewer_ui.rs`, `src/app/scm_ui.rs`):
  - El clic derecho sobre una fila de Files, sobre el fondo del árbol, sobre una fila de Changes y sobre el texto del editor (con o sin selección) muestra el menú en el siguiente frame presentado.
  - Al abrir cualquier `Prompt::ContextMenu` se pide un repintado inmediato.
  - Ninguna construcción de menú hace E/S ni lanza hilos en el camino del clic. La lista de editores externos se detecta una sola vez y queda en caché (`detect_editors(false)` ya no hace nada si está en curso o detectada).
  - Medición: nueva marca en `--bench perf` (`context_menu_open`) del tiempo entre el evento de pulsación y el `present` que contiene el menú.

- **Temas de código** (`src/config/code_theme.rs`, `assets/code-themes/`):
  - Un tema de código tiene siempre dos variantes, `dark` y `light`. xlr8 usa la variante del modo de la app (`Variant::Dark` o `Variant::Light` del tema de app activo).
  - **`xlr8` (por defecto):** el comportamiento actual. Fondo igual al de la terminal (`background` del tema de app, negro en xlr8 Dark) y colores de sintaxis de `ui.syntax` del tema de app.
  - **Incluidos y embebidos en el binario** (`include_str!`), con la paleta oficial de cada proyecto:
    - `One` → One Dark / One Light (Atom, MIT).
    - `GitHub` → GitHub Dark / GitHub Light (primer/github-vscode-theme, MIT).
    - `Tokyo Night` → Tokyo Night / Tokyo Night Day (enkia/tokyo-night-vscode-theme, MIT).
    - `Catppuccin` → Mocha / Latte (catppuccin, MIT).
  - **Personalizados:** archivos `code-themes/*.json` en el directorio de configuración (`Paths::code_themes_dir()`), con recarga en caliente gracias al watcher de configuración existente (SPEC 04). Un archivo inválido se ignora con un aviso en el log y un toast, y la lista sigue con los demás.
  - **Regla de modos:** la variante `dark` debe tener un fondo con luminancia relativa ≤ 0,2. La variante `light` debe tenerla ≥ 0,6. El texto (`foreground`) debe contrastar al menos 4,5:1 con su fondo. Se comprueba con `src/config/contrast.rs`. Una variante que no cumple se descarta (aviso en el log y toast) y en ese modo se usa `xlr8`. Los cuatro temas incluidos lo cumplen por test.
  - **Qué cubre el fondo del tema:** el cuerpo del código y el gutter del editor, la vista de diff (SPEC 13) y los diffs de Source Control (SPEC 17). Las pestañas del editor, la barra de estado, la bandeja Problems y el resto de la app siguen con el tema de app.
  - Los colores de diff añadido/borrado siguen saliendo del tema de app y se mezclan sobre el fondo del tema de código para mantener 4,5:1.
  - Cambiar de tema de código no vuelve a resaltar: los spans ya guardan `SyntaxColor` y se resuelven al pintar (SPEC 13).

- **Selector del tema de código en Settings** (`src/ui/settings/themes.rs`):
  - Solo se elige en **Settings › Themes**, en un apartado nuevo «Code theme» debajo de la galería de temas de app. No hay comando en la paleta.
  - Tarjetas con una vista previa de unas líneas de código en la variante del modo actual, con `xlr8` primero y marcado «Default». Siguen los cuatro incluidos y después los personalizados.
  - Un botón «Open folder» abre `code-themes/` en el gestor de archivos.
  - Elegir una tarjeta escribe `code_editor.theme` en `config.json` y aplica el tema al instante.

- **Nuevo aspecto del editor** (`src/ui/viewer/code.rs`, `src/ui/viewer/mod.rs`):
  - **Tamaño de fuente propio:** `code_editor.font_size` (misma familia monoespaciada que la terminal). Sin valor, usa el tamaño de la terminal menos 2 px, con un mínimo de 9. El zoom de la app (SPEC 10) lo escala igual que al resto.
  - **Interlineado:** `code_editor.line_height`, multiplicador del alto de la fuente, 1,5 por defecto, rango 1,0–2,0.
  - **Gutter:** números de línea atenuados (`gutter_foreground` del tema de código). El número de la línea del cursor va en `gutter_active_foreground`. Hay más aire entre los números y el código.
  - **Línea actual:** fondo sutil `current_line` en toda la línea del cursor cuando no hay selección.
  - **Guías de indentación** (`code_editor.indent_guides`, defecto `true`): una línea vertical de 1 px físico por cada nivel de indentación (según `tab_size`) en las líneas visibles. Las líneas en blanco heredan el nivel de su vecina más profunda. La guía del bloque que contiene el cursor usa `indent_guide_active`.
  - **Pareja de corchetes** (`code_editor.bracket_matching`, defecto `true`): con el cursor junto a `(`, `)`, `[`, `]`, `{` o `}`, ambos corchetes se marcan con un recuadro `bracket_match`. La búsqueda ignora los que están en strings y comentarios (spans de `SyntaxColor::String`/`Comment`) y se corta a 5 000 líneas del cursor. Solo se recalcula cuando el cursor o el buffer cambian, nunca cada frame.

- **Plegado de código** (`src/files/fold.rs`, `src/lint/worker.rs`, `src/ui/viewer/code.rs`):
  - `code_editor.folding`, defecto `true`.
  - **Detección:** en lenguajes con llaves, cada `{…}`, `[…]` o `(…)` que abre en una línea y cierra en otra posterior es un rango. Se reutiliza el escáner de delimitadores de `src/lint/local.rs`, que ya ignora strings y comentarios. En Python, YAML, TOML y archivos sin llaves los rangos salen de la indentación. En Markdown y MDX salen de los encabezados (`#` hasta el siguiente encabezado de igual o menor nivel).
  - Se calcula en `lint-worker` con el mismo debounce de ~200 ms que la validación local (y al abrir el archivo), aunque `local_validation` esté desactivada. Un resultado de una versión antigua del buffer se descarta.
  - **UI:** un chevron en el gutter de cada línea que abre un rango, atenuado y con más brillo al pasar el ratón. Un clic pliega o despliega. Una línea plegada muestra una píldora `⋯` tras su último carácter, y un clic en ella la despliega.
  - **Atajos:** `editor_fold` (`Ctrl+Shift+[`, `Cmd+Option+[` en macOS) pliega el rango más interno que contiene el cursor. `editor_unfold` (`Ctrl+Shift+]`, `Cmd+Option+]`) lo despliega. `editor_fold_all` y `editor_unfold_all` van sin atajo, en la paleta. Todos se pueden reasignar (SPEC 07).
  - **Coherencia:** mover el cursor dentro de un rango plegado (con teclado, `Ctrl+G`, `F8`, búsqueda o un clic en Problems) lo despliega. Una edición desplaza los rangos plegados según las líneas añadidas o borradas. Un rango que desaparece en el siguiente cálculo se despliega.
  - El estado plegado vive en memoria por pestaña y no se guarda en `session.json`.

- **Más lenguajes** (`src/files/highlight.rs`, `assets/syntaxes/`):
  - Gramáticas propias en `.sublime-syntax` (MIT, escritas para xlr8):
    - **Astro (`.astro`):** el frontmatter entre `---` incrusta TypeScript. El resto es HTML con expresiones `{…}` que incrustan TypeScript/JSX, más `<script>` (TypeScript) y `<style>` (CSS, o SCSS con `lang="scss"`).
    - **MDX (`.mdx`):** Markdown con líneas `import`/`export` (JavaScript), etiquetas JSX y expresiones `{…}`.
    - **Prisma (`.prisma`):** `model`, `enum`, `datasource`, `generator`, `type`, tipos escalares, atributos `@`/`@@`, comentarios `//` y `///`.
  - Las gramáticas se añaden al `SyntaxSet` de `two-face` una sola vez, de forma perezosa, en `highlight-worker`. Nunca en el arranque ni en el hilo de UI.
  - **Archivos que hoy salen como texto plano y pasan a una gramática existente** (por extensión o nombre exacto; la lista final está en `detect` y se cubre con un test):
    - `.mjs`, `.cjs` → JavaScript.
    - `.mts`, `.cts`, `*.svelte.ts` → TypeScript.
    - `.jsonc`, `.json5`, `.code-workspace`, `.babelrc`, `.prettierrc`, `.eslintrc`, `.swcrc`, `bun.lock`, `tsconfig.*.json`, `jsconfig.json` → JSON.
    - `.env`, `.env.*` (`.env.local`, `.env.production`…) → DotENV.
    - `.pcss`, `.postcss` → CSS.
    - `.npmrc`, `.editorconfig`, `.gitattributes` → INI o Git, según la gramática disponible.
    - `Dockerfile.*`, `*.dockerfile` → Dockerfile.
  - El autocompletado por palabras (SPEC 19), los delimitadores, el plegado y los comentarios con `Ctrl+/` (SPEC 18) funcionan en Astro, MDX y Prisma. Prefijos de comentario: Astro `<!-- -->` en HTML y `//` en frontmatter y expresiones; MDX `{/* */}`; Prisma `//`.

- **Iconos de archivos** (`src/ui/files/file_icons.rs`, `assets/file-icons/`, `scripts/file_icons.py`):
  - Iconos nuevos a color para `.astro`, `.mdx` y `.prisma`.
  - **Markdown y archivos de proyecto destacados** (por nombre, sin distinguir mayúsculas, con o sin `.md`):
    - Con el logo oficial que ya está en `assets/brands/`: `CLAUDE.md` → Claude, `GEMINI.md` → Gemini, `.github/copilot-instructions.md` → Copilot, `.cursorrules` y `.cursor/rules/*.mdc` → Cursor.
    - Con símbolos geométricos nuevos de xlr8: `AGENTS.md` → robot, `README` → libro, `SECURITY` → escudo, `LICENSE`/`LICENCE`/`COPYING` → balanza, `CHANGELOG`/`HISTORY` → historial, `CONTRIBUTING` → personas, `CODE_OF_CONDUCT` → corazón, `ROADMAP` → mapa, `TODO` → check.
    - El nombre exacto gana sobre la extensión. Un `.md` cualquiera mantiene el icono de Markdown.
    - **Desviación (paso 15):** los iconos se resuelven solo por el nombre del archivo, sin mirar la carpeta. `copilot-instructions.md` muestra el logo de Copilot esté donde esté, y cualquier `.mdc` el de Cursor.

- **Configuración, atajos, Settings y documentación:**
  - Claves nuevas en `code_editor` (`src/config/mod.rs`): `theme`, `font_size`, `line_height`, `indent_guides`, `bracket_matching`, `folding`.
  - Acciones nuevas en `src/bindings.rs`: `editor_fold`, `editor_unfold`, `editor_fold_all`, `editor_unfold_all`.
  - Controles nuevos en **Settings › Code Editor** (tamaño de fuente, interlineado y los tres interruptores) y el apartado «Code theme» en **Settings › Themes**.
  - Documentación: `docs/editor.md`, `docs/themes.md` (formato de `code-themes/*.json`), `docs/configuration.md`, `docs/shortcuts.md`, `schemas/config.schema.json`, `schemas/` (esquema nuevo `code-theme.schema.json`), `assets/themes/LICENSES.md` (licencias de los temas de código), `README.md`, `docs/ROADMAP.md` y `CHANGELOG.md`.

**Fuera de alcance (para specs futuras):**

- Visor de imágenes y PDF con panel de detalles → SPEC 23.
- Vista previa de Markdown con `Ctrl+Shift+V` → SPEC 24.
- Monokai (y Monokai Pro): su paleta Pro es comercial y no tiene variante clara oficial. Se descartó.
- Editor visual de temas de código dentro de Settings (los personalizados se escriben a mano en JSON).
- Familia de fuente distinta para el editor.
- Minimapa, multicursor, ligaduras tipográficas y wrap de líneas largas.
- Guardar el estado plegado entre sesiones.
- Elegir el tema de código desde la paleta de comandos.
- Servidor de lenguaje (LSP) para Astro, MDX o Prisma.

## Modelo de datos

### Tema de código (`src/config/code_theme.rs`)

```rust
/// A code theme: always a dark and a light variant (SPEC 22).
#[derive(Debug, Clone, PartialEq)]
pub struct CodeTheme {
    pub name: String,            // "xlr8", "One", "GitHub", "Tokyo Night", "Catppuccin", or the file's name
    pub source: CodeThemeSource,
    pub dark: Option<CodeThemeVariant>,  // None: invalid or missing → xlr8 in dark mode
    pub light: Option<CodeThemeVariant>, // None: invalid or missing → xlr8 in light mode
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeThemeSource {
    Default,          // "xlr8": follows the app theme
    Builtin,          // assets/code-themes/*.json, embedded
    User(PathBuf),    // config_dir/code-themes/*.json
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeThemeVariant {
    pub background: Rgb,
    pub foreground: Rgb,
    pub gutter_foreground: Rgb,
    pub gutter_active_foreground: Rgb,
    pub current_line: Rgb,
    pub selection: Rgb,
    pub indent_guide: Rgb,
    pub indent_guide_active: Rgb,
    pub bracket_match: Rgb,
    pub syntax: ResolvedSyntax, // SPEC 13/18 tokens, all resolved
}
```

Formato JSON (`assets/code-themes/one.json` y `code-themes/*.json`):

```json
{
  "name": "One",
  "dark":  { "background": "#282c34", "foreground": "#abb2bf", "gutter_foreground": "#636d83", "...": "...", "syntax": { "keyword": "#c678dd", "...": "..." } },
  "light": { "background": "#fafafa", "foreground": "#383a42", "...": "..." }
}
```

- En los temas personalizados, todos los campos de una variante son opcionales salvo `background` y `foreground`. Los que faltan se derivan como en `resolve_ui` (SPEC 13): `syntax.*` de la tabla existente, `gutter_foreground` = mezcla 45 % de foreground sobre background, `current_line` = mezcla 6 %, `indent_guide` = mezcla 12 %, `indent_guide_active` = mezcla 30 %, `bracket_match` = mezcla 20 %, `selection` = mezcla 25 %.
- Los incluidos definen todos los campos.
  - **Desviación aprobada (paso 4):** las paletas oficiales no llegan a 4,5:1 en varios colores de sintaxis (sobre todo One Light y Catppuccin Latte). Los que fallan se aclaran u oscurecen sin cambiar el tono hasta llegar a 4,5:1; el resto queda oficial.
- El tema resuelto para pintar (`ResolvedCodeTheme`) se calcula una vez al cambiar de tema de app, de tema de código o de archivo en `code-themes/`, nunca por frame.

### Configuración ampliada (`src/config/mod.rs`)

```rust
// Fields added to CodeEditorConfig (SPEC 18/19):
pub theme: String,           // default: "xlr8"; unknown name → "xlr8" with a log warning
pub font_size: Option<f32>,  // default: None (terminal size - 2, min 9); clamped to 8..=32
pub line_height: f32,        // default: 1.5; clamped to 1.0..=2.0
pub indent_guides: bool,     // default: true
pub bracket_matching: bool,  // default: true
pub folding: bool,           // default: true
```

`Paths::code_themes_dir()` → `config_dir/code-themes`.

### Plegado (`src/files/fold.rs`)

```rust
/// A foldable range: `start_line` stays visible, `start_line + 1..=end_line` hide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FoldRange {
    pub start_line: u32, // 0-based
    pub end_line: u32,   // 0-based, inclusive, > start_line
}

pub enum FoldStrategy {
    Brackets,    // brace languages: reuses lint::local's delimiter scanner
    Indentation, // Python, YAML, TOML, plain text
    Headings,    // Markdown, MDX
}
```

Petición y evento:

- `LintRequest::Folds { doc: DocId, version: u64, path: PathBuf, text: Arc<str>, tab_size: u8 }`.
- `UserEvent::FoldRangesReady { doc: DocId, version: u64, ranges: Arc<[FoldRange]> }`.

Estado por pestaña del editor (`src/ui/viewer/mod.rs`), en memoria:

```rust
pub fold_ranges: Arc<[FoldRange]>, // sorted by start_line
pub folded: BTreeSet<u32>,         // start lines currently folded
pub bracket_pair: Option<(TextPos, TextPos)>, // recalculated on cursor/buffer change
```

El paso de línea visible a línea del buffer (saltando las plegadas) se calcula una vez por cambio de `folded` o de `fold_ranges`, no por frame.

## Plan de implementación

1. **Medir y arreglar los menús contextuales.** Añadir la marca `context_menu_open` a `--bench perf` (`src/app/bench_perf.rs`), medir clic derecho → `present` en Files, Changes y el texto del editor, y documentar la causa en esta spec. Corregirla: repintado inmediato al abrir `Prompt::ContextMenu` y nada de E/S ni hilos en el camino del clic. Verificar que la marca baja a un frame.
2. **Popup y superficies flotantes opacas.** En `src/ui/viewer/complete.rs` cerrar la capa con `finish_layer()` antes de la superficie y usar `Elevation::Overlay`. Hacer lo mismo con el tooltip de diagnósticos y cualquier superficie del editor pintada sobre el texto. Añadir un test de `UiDrawList` que compruebe que la superficie del popup queda en una capa posterior a los glifos del código.
3. **Modelo y carga de temas de código.** Crear `src/config/code_theme.rs` (parseo, derivación de campos, regla de modos y contraste) con tests de validación y fallback a `xlr8`. Añadir `Paths::code_themes_dir()` y `code_editor.theme`.
4. **Temas incluidos y licencias.** Crear `assets/code-themes/{one,github,tokyo-night,catppuccin}.json` con las paletas oficiales y actualizar `assets/themes/LICENSES.md`. Añadir un test que compruebe que los cuatro cumplen la regla de modos y el contraste 4,5:1 de `foreground` y de cada token de sintaxis sobre su fondo.
5. **Temas personalizados con recarga en caliente.** Cargar `code-themes/*.json` en `settings-worker` (fuera del hilo de UI), observarlo con el watcher de configuración existente, mostrar un toast si un archivo es inválido, y añadir `schemas/code-theme.schema.json`.
6. **Aplicar el tema de código al editor y a los diffs.** Resolver `ResolvedCodeTheme` al cambiar de tema y usarlo en `src/ui/viewer/code.rs` (cuerpo y gutter), `src/ui/viewer/diff.rs` y los diffs de Source Control, mezclando los colores de diff sobre el fondo del tema de código.
7. **Apartado «Code theme» en Settings › Themes.** Añadir en `src/ui/settings/themes.rs` las tarjetas con vista previa, el botón «Open folder» y la escritura de `code_editor.theme`.
8. **Fuente, interlineado, gutter y línea actual.** Añadir `font_size` y `line_height` a `CodeEditorConfig`, el layout del editor con su propio tamaño y alto de línea, los números atenuados con el número activo resaltado y el fondo de la línea actual. Añadir los controles en Settings › Code Editor.
9. **Guías de indentación.** Calcular el nivel de las líneas visibles (las líneas en blanco heredan de su vecina) y pintar las guías con la guía activa resaltada. Tests unitarios del cálculo de niveles.
10. **Pareja de corchetes.** Crear la búsqueda acotada (5 000 líneas, ignorando strings y comentarios) recalculada al cambiar cursor o buffer, y pintar el recuadro. Tests unitarios con strings, comentarios y corchetes anidados.
11. **Cálculo de rangos de plegado.** Crear `src/files/fold.rs` con las estrategias `Brackets`, `Indentation` y `Headings`, `LintRequest::Folds` y `UserEvent::FoldRangesReady`, con tests unitarios por estrategia y un test de rendimiento (< 5 ms en un archivo de 10 000 líneas en release).
12. **UI del plegado.** Añadir chevrons en el gutter, la píldora `⋯`, el mapeo de líneas visibles, el despliegue automático al mover el cursor dentro, el ajuste por ediciones y las acciones `editor_fold`, `editor_unfold`, `editor_fold_all` y `editor_unfold_all` en `src/bindings.rs`.
13. **Gramáticas Astro, MDX y Prisma.** Crear `assets/syntaxes/{Astro,MDX,Prisma}.sublime-syntax` y añadirlos al `SyntaxSet` de forma perezosa en `highlight-worker`. Medir el coste de esa primera carga en release y, si pasa de 50 ms, precompilar el set en `build.rs`. Tests: resaltado de frontmatter, expresiones y `<style>` en Astro, JSX en MDX y atributos en Prisma.
14. **Mapeo de extensiones y nombres.** Ampliar `detect` en `src/files/highlight.rs` con la lista de archivos web, más los prefijos de comentario de Astro, MDX y Prisma para `Ctrl+/`. Añadir un test que recorra la lista y exija una gramática no vacía para cada entrada.
15. **Iconos.** Generar con `scripts/file_icons.py` los iconos de `.astro`, `.mdx`, `.prisma` y los símbolos (robot, libro, escudo, balanza, historial, personas, corazón, mapa, check). Mapear en `src/ui/files/file_icons.rs` los nombres destacados, con los logos de `assets/brands/` para CLAUDE, GEMINI, Copilot y Cursor. Tests del mapeo por nombre.
16. **Documentación y cierre de release `v1.2.0`.** Regenerar `schemas/config.schema.json` y actualizar `docs/editor.md`, `docs/themes.md`, `docs/configuration.md`, `docs/shortcuts.md`, `README.md` y `CHANGELOG.md`. Añadir SPEC 23 y SPEC 24 a `docs/ROADMAP.md` y quitar «Plegado de código» de «Después de 1.0» (el minimapa se queda). Subir `Cargo.toml` a `1.2.0`, verificar los criterios y marcar la spec como `Implementado`.

## Criterios de aceptación

- [ ] Con `Ctrl+Space` en el editor, el popup de autocompletado tiene fondo opaco y ningún carácter del código se ve a través de él, en xlr8 Dark, xlr8 Light y con cualquier tema de código.
- [ ] El tooltip de diagnósticos tampoco deja ver el código a través.
- [x] El clic derecho sobre una fila de Files, el fondo del árbol, una fila de Changes y el texto del editor (con selección y sin ella) muestra el menú en el siguiente frame. `--bench perf` reporta `context_menu_open` ≤ 1 frame (≤ 16,7 ms a 60 Hz) en la máquina de referencia.
- [x] Con `code_editor.theme: "xlr8"`, el editor se ve con el fondo de la terminal (negro en xlr8 Dark) y los colores de sintaxis del tema de app, igual que en v1.1.0 salvo el nuevo aspecto.
- [ ] Elegir One, GitHub, Tokyo Night o Catppuccin en Settings › Themes › Code theme cambia al instante el fondo y los colores del cuerpo del código, el gutter, la vista de diff y los diffs de Source Control, sin cambiar pestañas, barra de estado, Problems ni el resto de la app.
- [x] Con un tema de app claro, los cuatro temas incluidos muestran su variante clara (fondo con luminancia ≥ 0,6). Con uno oscuro muestran la variante oscura (≤ 0,2). Un test lo verifica junto al contraste 4,5:1.
- [ ] Un archivo nuevo en `code-themes/` aparece en Settings sin reiniciar. Editarlo se aplica al instante si está activo. Un JSON inválido o una variante que incumple la regla de modos muestra un toast y deja `xlr8` en ese modo, sin cerrar xlr8.
- [x] El tema de código no aparece en la paleta de comandos.
- [x] Con la configuración por defecto, el texto del editor es 2 px más pequeño que el de la terminal y el alto de línea es 1,5 veces el tamaño de la fuente. Cambiar `code_editor.font_size` o `code_editor.line_height` en Settings › Code Editor se aplica sin reiniciar.
- [x] Los números de línea se ven atenuados. El de la línea del cursor resalta y esa línea tiene un fondo sutil.
- [ ] Las guías de indentación se pintan en cada nivel de las líneas visibles y la del bloque del cursor resalta. Con `indent_guides: false` desaparecen.
- [ ] Con el cursor junto a un corchete, se marcan él y su pareja. Un corchete dentro de un string o comentario no se empareja con uno de código. Con `bracket_matching: false` no se marca nada.
- [x] Un archivo `.rs`, `.ts` o `.astro` muestra chevrons en las líneas que abren bloques multilínea. Un `.py` o `.yaml` los muestra por indentación y un `.md` por encabezados.
- [ ] Clic en el chevron o `Ctrl+Shift+[` pliega el bloque y muestra `⋯`. Clic en `⋯`, en el chevron o `Ctrl+Shift+]` lo despliega. «Fold All» y «Unfold All» funcionan desde la paleta.
- [ ] Saltar con `Ctrl+G`, `F8`, la búsqueda o Problems a una línea plegada la despliega. Escribir encima de un bloque plegado lo mantiene plegado en su nueva posición.
- [x] Un `.astro` resalta el frontmatter como TypeScript, el marcado como HTML, `{expresiones}` como TypeScript y `<style>` como CSS. Un `.mdx` resalta Markdown, `import`/`export` y JSX. Un `.prisma` resalta modelos, tipos y atributos. `Ctrl+/` comenta con el prefijo correcto en los tres.
- [x] Cada extensión y nombre de la lista de archivos web abre con resaltado. Un test lo verifica.
- [x] `.astro`, `.mdx` y `.prisma` tienen icono propio en Files. `CLAUDE.md`, `GEMINI.md`, `.github/copilot-instructions.md` y `.cursorrules` muestran el logo de su herramienta. `AGENTS.md`, `README.md`, `SECURITY.md`, `LICENSE`, `CHANGELOG.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `ROADMAP.md` y `TODO.md` muestran su símbolo.
- [x] La primera apertura de un `.astro` no bloquea el hilo de UI (la gramática carga en `highlight-worker`). El arranque de xlr8 no cambia en `--bench perf` (diferencia ≤ 5 % frente a v1.1.0).
- [ ] Con un archivo de 10 000 líneas abierto y sin teclear, la CPU está en 0 %. Teclear en él no sube la latencia de tecla a `present` de `--bench perf` más de un 5 % frente a v1.1.0.
- [ ] `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo build --release` pasan en Windows, Linux y macOS.

**Verificación al cierre (2026-12-13, Windows, RTX 4050):**

- `fmt`, `clippy`, `cargo test` y el build release pasan. Algún test de shell en vivo falla en paralelo y pasa en serie.
- `context_menu_open`: 4,9 ms (Files), 2,8 ms (Changes), 1,7 ms (texto del editor).
- Arranque frente a v1.1.0, mediana de 8 ejecuciones alternas: +1,0 %.
- Latencia de `--bench typing` (editor de entrada del terminal) sin regresión; no se midió tecleando en un archivo de 10 000 líneas.
- CPU en reposo con un archivo de 10 000 líneas abierto: 0 ms en 5 s (a los 10, 25 y 45 s).
- Vistos en capturas: temas oscuro y claro, gutter, línea actual, guías, chevrons, resaltado de Astro, recarga en caliente de un tema propio, toast de tema inválido y cambios de `font_size` e `indent_guides` sin reiniciar.
- Pendiente a mano (requieren ratón o teclado): popup y tooltip opacos, elegir tema en Settings y diffs, lista de temas propios en Settings, guía activa, caja de corchetes, plegar y desplegar, saltos a líneas plegadas e iconos en Files. Linux y macOS, en CI.

## Decisiones

- **Sí:** dividir la petición en tres specs (22 editor, 23 imágenes y PDF, 24 vista previa de Markdown). Seis áreas en una sola release serían imposibles de verificar de forma fiable.
- **Sí:** arreglar el popup cerrando la capa (`finish_layer()`) y usando `Elevation::Overlay`, como el selector de ramas. Es la causa real (rects antes que glifos por capa) y no cuesta nada en rendimiento.
- **Sí:** medir el menú contextual antes de tocarlo. La construcción no hace E/S, así que la causa no es evidente; un arreglo a ciegas podría no tocar el problema real.
- **Sí:** temas de código separados del tema de app, siempre con variante oscura y clara elegida por el modo de la app. Cumple la regla del usuario (oscuro en dark mode, claro en light mode) sin que tenga que cambiar el tema de código al cambiar de modo.
- **Sí:** `xlr8` como tema de código por defecto, que reproduce el aspecto actual (fondo de la terminal y `ui.syntax` del tema de app). Nada cambia para quien no toca el ajuste.
- **Sí:** One, GitHub, Tokyo Night y Catppuccin, todos MIT y con variante clara oficial.
- **No:** Monokai ni Monokai Pro. La paleta Pro es comercial y ninguno tiene variante clara oficial. Lo pidió el usuario y se descartó con su confirmación.
- **Sí:** temas de código personalizados en `code-themes/*.json` con recarga en caliente, como los temas de app (SPEC 04). El usuario lo pidió.
- **Sí:** el tema de código cubre el cuerpo y el gutter del editor y todos los diffs, pero no las pestañas, la barra de estado ni Problems. Todo el código se ve igual y el resto de la app conserva su identidad.
- **Sí:** elegir el tema de código solo en Settings › Themes, en un apartado debajo de la galería. Lo pidió el usuario.
- **Sí:** tamaño de fuente propio del editor con la misma familia que la terminal. Una segunda familia costaría otro juego de glifos en el atlas (RAM y VRAM); otro tamaño de la misma fuente cuesta mucho menos.
- **No:** familia de fuente propia del editor. Mismo motivo de consumo.
- **Sí:** guías, chevrons y pareja de corchetes solo sobre las líneas visibles y recalculados al cambiar cursor o buffer. Coste por frame acotado al viewport, como el resto del render (SPEC 13).
- **Sí:** calcular el plegado en `lint-worker` reutilizando su escáner de delimitadores y su debounce. No añade un hilo nuevo y ya ignora strings y comentarios.
- **Sí:** plegado por llaves en lenguajes con llaves, por indentación en Python/YAML/TOML y por encabezados en Markdown. Lo confirmó el usuario y cubre bien cada familia.
- **No:** guardar el estado plegado en `session.json`. Añade formato y migraciones a cambio de poco; se reconsidera si se pide.
- **Sí:** gramáticas propias en `.sublime-syntax` para Astro, MDX y Prisma, incrustando las de TypeScript, HTML, CSS y Markdown que ya trae `two-face`. Cero dependencias nuevas y la misma ruta de resaltado por rangos.
- **Sí:** cargar esas gramáticas de forma perezosa en `highlight-worker` y precompilar en `build.rs` solo si la medición supera 50 ms. Se evita complejidad en el build si no hace falta.
- **Sí:** iconos destacados por nombre con los logos de marca ya incluidos (CLAUDE, GEMINI, Copilot, Cursor) y símbolos propios para el resto. Lo confirmó el usuario; los logos ya están en el binario.

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Añadir gramáticas al `SyntaxSet` obliga a re-enlazarlo y la primera carga se vuelve lenta | Ocurre solo en `highlight-worker` y una vez. El paso 13 lo mide y precompila en `build.rs` si pasa de 50 ms. |
| La gramática de Astro falla con casos raros (expresiones con `}` en strings, `<script>` con atributos) | Incrusta las gramáticas probadas de TypeScript y HTML. Los tests cubren frontmatter, expresiones, `<script>` y `<style>`. Un fallo cae en resaltado parcial, nunca en error. |
| El mapeo de líneas visibles con plegado rompe scroll, selección, búsqueda o diagnósticos | Un único mapeo (buffer ↔ visible) usado por todos. Mover el cursor a una línea oculta siempre despliega. Hay tests del mapeo con rangos anidados. |
| Un tema personalizado con colores de sintaxis de bajo contraste | La regla de modos y el contraste de `foreground` se validan. Los tokens de sintaxis de los temas personalizados solo generan un aviso en el log, no se rechazan. |
| `Ctrl+Shift+[` no se puede pulsar en teclados con `[` en AltGr (p. ej. español) | Las acciones se pueden reasignar (SPEC 07) y están en la paleta. Los chevrons funcionan con el ratón. |
| El tamaño de fuente propio duplica entradas del atlas de glifos | Mismo atlas y misma familia. Solo se rasterizan los glifos visibles del editor a su tamaño. El uso de VRAM se compara en `--bench perf`. |
| Los colores de diff sobre fondos no negros pierden contraste | Se mezclan sobre el fondo del tema de código con el mismo cálculo que SPEC 13 (4,5:1), y lo cubre un test por tema incluido. |

## Qué **no** entra en esta spec

- Visor de imágenes y PDF (SPEC 23).
- Vista previa de Markdown con `Ctrl+Shift+V` (SPEC 24).
- Monokai y Monokai Pro.
- Editor visual de temas de código y elección del tema desde la paleta.
- Familia de fuente propia del editor, minimapa, multicursor, ligaduras y wrap.
- Guardar el plegado entre sesiones.
- LSP para Astro, MDX o Prisma.

Cada uno de esos puntos, si entra, irá en su propia spec.
