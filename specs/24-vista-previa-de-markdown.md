# SPEC 24 — Vista previa de Markdown con Ctrl+Shift+V

> **Estado:** Implementado
> **Depende de:** SPEC 03 (enlaces), SPEC 14 (navegador integrado), SPEC 18 (editor con pestañas), SPEC 22 (temas de código y gramáticas), SPEC 23 (primitiva de imágenes, `media-worker`, `resvg` y `viewer_toggle_preview`)
> **Fecha:** 2026-12-13
> **Versión:** v1.2.0
> **Objetivo:** Alternar con `Ctrl+Shift+V` cualquier pestaña Markdown entre su código y una vista previa GFM con el tema del usuario, con bloques de código resaltados, alertas de GitHub, imágenes locales y remotas y diagramas Mermaid, sin coste cuando la vista previa no está visible.

## Por qué existe esta spec

Es la tercera de las tres specs que salieron de la petición original (ver SPEC 22).
El usuario quiere leer un `README.md`, un `CLAUDE.md` o la documentación del proyecto como se verá publicada, sin salir de xlr8.
La vista previa debe ir acorde al tema que eligió.

Prioridad de xlr8: el parseo corre fuera del hilo de UI.
El layout y el pintado se limitan a los bloques visibles.
Las imágenes remotas y los diagramas solo se cargan cuando se acercan a la vista.
Con la vista previa cerrada no hay ningún trabajo extra.

## Alcance

**Dentro:**

- **Alternancia** (`src/app/viewer_ui.rs`):
  - En una pestaña `.md`, `.markdown` o `.mdx`, `Ctrl+Shift+V` (`viewer_toggle_preview` de SPEC 23, `Cmd+Shift+V` en macOS) alterna entre el código (editor de SPEC 22) y la vista previa, en la misma ventana y la misma pestaña.
  - Un botón «Preview / Code» en la barra del editor hace lo mismo.
  - Un `.md` abre por defecto en código, y la vista elegida se recuerda por pestaña en memoria.
  - La vista previa refleja el buffer en memoria, sin necesidad de guardar.
  - Al volver al código, el cursor queda en la línea del bloque que estaba arriba de la vista previa, y al revés.
  - En `.mdx` se renderiza el Markdown. Las líneas `import`/`export` se omiten y el JSX se muestra como código en línea.

- **Parseo en segundo plano** (`src/markdown/parse.rs`, hilo `markdown-worker` o reutilizando `media-worker`, según el paso 2):
  - `pulldown-cmark` (Rust puro) con las extensiones GFM: tablas, tachado, listas de tareas, notas al pie, autolinks, más los encabezados con id para los anclajes.
  - Produce un árbol de bloques (`MdBlock`) con su rango de líneas de origen.
  - Se reparsea con debounce de 200 ms tras editar, y solo mientras la vista previa está visible.
  - Un resultado de una versión vieja del buffer se descarta.

- **Render** (`src/ui/viewer/markdown.rs`):
  - **Bloques:** encabezados `h1`–`h6` (con regla bajo `h1` y `h2`), párrafos, negrita, cursiva, tachado, código en línea, citas, listas ordenadas y no ordenadas anidadas, listas de tareas (casillas de solo lectura), tablas con alineación por columna y scroll horizontal si no caben, reglas horizontales y notas al pie con enlace de ida y vuelta.
  - **Tipografía:** texto proporcional de la UI (la fuente de interfaz de xlr8) para la prosa y la fuente monoespaciada del editor para el código. El ancho de lectura máximo es de unos 860 px lógicos, centrado.
  - **Tema:** colores de texto, enlaces, bordes y fondos del **tema de app**. Los bloques de código usan el **tema de código** de SPEC 22 (fondo y sintaxis) y las gramáticas de `two-face` y de SPEC 22, resaltados en `highlight-worker`. Cambiar cualquiera de los dos temas se aplica al instante.
  - **Bloques de código:** con la etiqueta del lenguaje y un botón «Copy» al pasar el ratón.
  - **Alertas de GitHub:** `> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` y `[!CAUTION]` con su icono, título y borde de color (`ui.accent`, `ui.success`, `ui.warning` y `ui.error` del tema de app).
  - **HTML en el Markdown:** se interpretan `<img>` (con `width`, `height` y `alt`), `<br>`, `<p align="center">`/`<div align="center">`, `<picture>` (usa el `<img>` de dentro) y `<details>`/`<summary>` (plegable). El resto del HTML se muestra como texto atenuado.
  - **Enlaces:**
    - `http(s)` se abre igual que un enlace de la terminal (SPEC 03/14), en el navegador integrado o en el del sistema según `browser`.
    - Un `#anclaje` desplaza a ese encabezado.
    - Una ruta relativa a otro `.md` o archivo lo abre en una pestaña (en la vista previa si es Markdown).
  - **Selección:** se puede seleccionar el texto de la vista previa y copiarlo con `Ctrl+C` como texto plano.
  - **Virtualización:** el layout (shaping y wrap) se calcula por bloque y se cachea por ancho. Solo se hace el layout de los bloques visibles y de un margen de una pantalla, como el visor de código.

- **Imágenes** (`src/ui/viewer/markdown.rs`, con la primitiva y `media-worker` de SPEC 23):
  - **Locales:** rutas relativas al archivo y absolutas, en los formatos de SPEC 23 (incluido SVG), decodificadas en el worker al tamaño mostrado.
  - **Remotas:** URLs `http(s)`, descargadas con `ureq` (ya incluido) en un hilo `md-fetch`:
    - Se crea de forma perezosa, con como mucho 4 descargas a la vez.
    - Solo se pide una imagen cuando su bloque está a menos de una pantalla de la vista.
    - Timeout de 10 s y límite de 20 MB por imagen. Sin cookies ni credenciales.
    - Caché en memoria LRU de 64 MB por sesión de xlr8, que reutilizan todas las pestañas.
    - Las insignias SVG (p. ej. de CI) se rasterizan con `resvg`.
  - **Mientras carga:** se reserva el espacio si `width`/`height` lo dicen, y si no un marcador de una línea con el texto alternativo. Al llegar, la imagen ocupa su sitio sin saltos en el bloque visible (el scroll se compensa).
  - **Error:** se muestra el texto alternativo con un icono de imagen rota y la URL en el tooltip.
  - **Ajuste:** `markdown.remote_images` (defecto `true`). Con `false`, las remotas se ven como enlace con su texto alternativo y no se hace ninguna petición de red.

- **Diagramas Mermaid** (`src/markdown/mermaid.rs`):
  - Se aplican a los bloques ` ```mermaid `, condicionados a la prueba técnica del paso 1.
  - Se renderiza en Rust puro (Mermaid → SVG con una crate elegida en el paso 1, MIT/Apache, MSRV 1.85, sin JavaScript ni navegador). Después se rasteriza con `resvg` en el worker.
  - Como mínimo debe soportar los diagramas `flowchart`/`graph`, `sequenceDiagram`, `classDiagram` y `stateDiagram`.
  - Solo se renderiza cuando el bloque se acerca a la vista. Se cachea por hash del código y del tema. Un timeout de 2 s por diagrama corta los casos patológicos.
  - El diagrama usa colores derivados del tema de app (fondo transparente, texto y bordes del tema).
  - Un diagrama no soportado o con error muestra su código resaltado y el error en una línea atenuada.
  - Un botón «Code» por diagrama alterna entre el diagrama y su código.
  - Si en el paso 1 ninguna crate cumple, los bloques Mermaid se muestran como código resaltado, Mermaid pasa al ROADMAP y se anota la desviación en esta spec.

- **Configuración y documentación:**
  - Objeto nuevo `markdown` en `config.json` (`src/config/mod.rs`): `remote_images` (`true`) y `mermaid` (`true`).
  - Controles nuevos en Settings › Code Editor, en el apartado «Markdown preview».
  - Documentación: `docs/editor.md` (sección «Markdown preview»), `docs/configuration.md`, `docs/shortcuts.md`, `schemas/config.schema.json`, `README.md`, `docs/ROADMAP.md`, `CHANGELOG.md` y licencias de terceros.

**Fuera de alcance (para specs futuras):**

- Vista lado a lado con scroll sincronizado.
- Marcar casillas de tareas desde la vista previa.
- Fórmulas matemáticas (KaTeX/LaTeX) y emojis por código `:shortcode:`.
- Exportar la vista previa a HTML o PDF.
- Diagramas Mermaid más allá de los cuatro tipos mínimos, PlantUML y Graphviz.
- Vista previa de otros formatos (AsciiDoc, reStructuredText, HTML).
- Caché de imágenes remotas en disco entre sesiones.

## Modelo de datos

### Árbol de bloques (`src/markdown/mod.rs`)

```rust
pub struct MdDocument {
    pub version: u64,
    pub blocks: Vec<MdBlock>,
    pub headings: Vec<(String, usize)>, // anchor id -> block index
}

pub struct MdBlock {
    pub kind: MdBlockKind,
    pub source_lines: (u32, u32), // 0-based, inclusive: maps preview <-> code
}

pub enum MdBlockKind {
    Heading { level: u8, id: String, inlines: Vec<Inline> },
    Paragraph(Vec<Inline>),
    Code { lang: Option<String>, text: Arc<str> },
    Mermaid { source: Arc<str> },
    Quote(Vec<MdBlock>),
    Alert { kind: AlertKind, blocks: Vec<MdBlock> }, // Note, Tip, Important, Warning, Caution
    List { ordered: Option<u64>, items: Vec<ListItem> }, // ListItem: task state + blocks
    Table { align: Vec<Align>, head: Vec<Vec<Inline>>, rows: Vec<Vec<Vec<Inline>>> },
    Image(ImageRef),
    Details { summary: Vec<Inline>, blocks: Vec<MdBlock> },
    Rule,
    FootnoteDef { label: String, blocks: Vec<MdBlock> },
    Html(String), // shown as muted text
}

pub enum Inline {
    Text(String), Strong(Vec<Inline>), Emphasis(Vec<Inline>), Strike(Vec<Inline>),
    Code(String), Link { href: String, children: Vec<Inline> }, Image(ImageRef),
    FootnoteRef(String), LineBreak,
}

pub struct ImageRef {
    pub src: ImageSrc, // Local(PathBuf) | Remote(String)
    pub alt: String,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub center: bool,
}
```

### Estado por pestaña (`src/ui/viewer/mod.rs`)

```rust
pub struct MarkdownPreview {
    pub doc: Option<Arc<MdDocument>>,
    pub scroll_y: f32,
    pub layout_cache: HashMap<(usize, u32), BlockLayout>, // (block, width px) -> layout; dropped on reparse or theme change
    pub images: HashMap<ImageKey, ImageSlot>,              // Pending | Ready(ImageId, w, h) | Failed(String)
    pub diagrams: HashMap<u64, DiagramSlot>,               // hash(source, theme) -> Pending | Ready | Failed(String)
    pub open_details: BTreeSet<usize>,
}
```

### Eventos (`src/event.rs`)

- `MarkdownParsed { doc: DocId, document: Arc<MdDocument> }`.
- `MarkdownImageReady { key: ImageKey, result: Result<DecodedImage, String> }`, compartido por todas las pestañas a través de la caché.
- `MermaidRendered { hash: u64, result: Result<DecodedImage, String> }`.

### Configuración (`src/config/mod.rs`)

```rust
pub struct MarkdownConfig {
    pub remote_images: bool, // default: true
    pub mermaid: bool,       // default: true
}
```

## Pendientes heredados de SPEC 23

Anotados por decisión del usuario (2026-12-14). Se resuelven dentro de esta spec, antes de cerrar la v1.2.0.

- **Colores del código al escribir (obligatorio, pedido por el usuario):** al editar, las líneas desde el cursor pierden el color un instante y lo recuperan. `HighlightCache::invalidate_from` borra los tramos antes de que `highlight-worker` responda. Deben seguir pintados los colores anteriores hasta que lleguen los nuevos, desplazándolos al insertar o quitar líneas y recortándolos a la longitud nueva, sin subir la latencia de tecla a `present`.
- **Indentación por archivo (pedido por el usuario):** el editor no mira el archivo; pie, `Tab`, `Enter` y guías usan siempre `code_editor.tab_size` e `insert_spaces`, así que un `.tsx` con 2 espacios dice «Spaces: 4». Al abrir se detecta del contenido (espacios o tabuladores y su ancho), después `.editorconfig` manda si existe, y la configuración queda como respaldo para archivos vacíos o sin sangría. Pulsar «Spaces: N» en el pie permite cambiarlo (espacios 2, 4 u 8, o tabuladores) para esa pestaña, en memoria.
- **Título del error en un PDF:** en un PDF protegido o dañado dice «Cannot show this image» y sale cortado con el panel de detalles abierto. Debe ser un texto corto que valga para imagen y PDF.
- **Búsqueda de PDF en ventana estrecha:** el campo queda tan pequeño que no se lee lo escrito.
- **Tirón al subir una imagen muy grande:** con 50 MP el bucle de eventos se detiene una vez 52–60 ms (en reposo, 6 ms) mientras se sube la textura. La tecla a `present` no debe empeorar frente a la v1.2.0 sin SPEC 23.
- **Contador de VRAM en `--bench perf`:** SPEC 23 lo pedía y falta el escenario.

El resto de la spec da por hechos, además, dos cambios de SPEC 23: MSRV **1.92** (no 1.85) y versión **v1.2.0** (no v1.4.0).

## Plan de implementación

1. **Prueba técnica de Mermaid.** Evaluar las crates de Mermaid → SVG en Rust puro: MSRV 1.85, licencia, aumento del binario y soporte de `flowchart`, `sequenceDiagram`, `classDiagram` y `stateDiagram`. Anotar en esta spec la elegida o la desviación.
2. **Parseo.** Añadir `pulldown-cmark` y crear `src/markdown/{mod,parse}.rs` (árbol `MdBlock` con rangos de líneas, alertas de GitHub, HTML soportado y anclajes), en un worker con debounce y descarte por versión. Tests de cada tipo de bloque y de los rangos de origen.
3. **Alternancia y esqueleto de la vista previa.** Cablear `viewer_toggle_preview` y el botón en pestañas `.md`/`.markdown`/`.mdx`, con la sincronización de posición código ↔ vista previa y el render de párrafos y encabezados con layout virtualizado por bloque.
4. **Bloques completos.** Añadir listas, tareas, citas, tablas, reglas, notas al pie, `<details>`, HTML atenuado y la selección y copia de texto.
5. **Bloques de código y alertas.** Resaltar con `highlight-worker` y el tema de código de SPEC 22, con etiqueta, botón «Copy» y las cinco alertas con icono y color.
6. **Enlaces.** Añadir los enlaces externos por la ruta de SPEC 03/14, los anclajes y la apertura de rutas relativas en una pestaña.
7. **Imágenes locales.** Decodificar con `media-worker` y la primitiva de SPEC 23, con marcador, compensación de scroll y error con texto alternativo.
8. **Imágenes remotas.** Crear el hilo perezoso `md-fetch` (4 descargas a la vez, carga por cercanía, 10 s, 20 MB, LRU de 64 MB, SVG con `resvg`) y `markdown.remote_images`. Tests de la LRU y de los límites con un servidor HTTP local de prueba.
9. **Mermaid.** Renderizar por cercanía con caché por hash y timeout, con colores del tema, el botón «Code» y el respaldo a código, más `markdown.mermaid` (o, según el paso 1, el respaldo a código resaltado y la entrada en el ROADMAP).
10. **Settings y documentación, cierre de release `v1.4.0`.** Añadir el apartado «Markdown preview» en Settings › Code Editor, regenerar `schemas/config.schema.json` y actualizar `docs/editor.md`, `docs/configuration.md`, `docs/shortcuts.md`, `README.md`, `docs/ROADMAP.md` (quitar «vista previa de Markdown» de «Después de 1.0»), `CHANGELOG.md` y licencias. Subir `Cargo.toml` a `1.4.0`, verificar los criterios y marcar la spec como `Implementado`.

## Criterios de aceptación

- [x] Un archivo con 2 espacios muestra «Spaces: 2», otro con 4 «Spaces: 4» y uno con tabuladores «Tabs», y `Tab`, `Enter` y las guías respetan el valor.
- [x] Pulsar el indicador del pie cambia la indentación de esa pestaña sin tocar `config.json`.
- [x] Al escribir, insertar o borrar líneas en el editor, el código ya coloreado no pasa a texto sin color en ningún fotograma.

- [ ] En una pestaña `README.md`, `Ctrl+Shift+V` muestra la vista previa en la misma ventana y otra pulsación vuelve al código. El botón «Preview / Code» hace lo mismo.
- [x] `Ctrl+Shift+V` en una terminal sigue pegando.
- [ ] Editar el Markdown y volver a la vista previa muestra el cambio sin guardar.
- [x] Alternar mantiene a la vista la misma zona del documento (±1 bloque).
- [x] Se renderizan encabezados, negrita, cursiva, tachado, código en línea, listas anidadas, tareas, citas, tablas alineadas, reglas, notas al pie y `<details>` plegables.
- [ ] Los colores del texto siguen al tema de app y los bloques de código al tema de código. Cambiar cualquiera de los dos actualiza la vista previa al instante.
- [x] Un bloque ` ```rust ` o ` ```astro ` sale resaltado con su etiqueta, y «Copy» copia su contenido.
- [x] Las cinco alertas de GitHub (`NOTE`, `TIP`, `IMPORTANT`, `WARNING`, `CAUTION`) se ven con su icono y color.
- [x] Un enlace `https://` se abre como los de la terminal. Un `#anclaje` desplaza a su encabezado. Un enlace relativo a otro `.md` lo abre en una pestaña.
- [x] Una imagen local relativa y un `<img width="120">` centrado con `<p align="center">` se ven a su tamaño.
- [x] Una imagen remota y una insignia SVG remota aparecen al cargar, sin bloquear el scroll ni la escritura. Una URL caída muestra el texto alternativo.
- [x] Con `markdown.remote_images: false` no se hace ninguna petición de red (comprobado con el servidor de prueba) y se ve el enlace.
- [x] Un bloque `mermaid` de tipo `flowchart` o `sequenceDiagram` se ve como diagrama con colores del tema, y «Code» muestra su código. Un diagrama con error muestra el código y el mensaje. (Si el paso 1 registró la desviación, el bloque se ve como código resaltado.)
- [ ] Un `README.md` de 5 000 líneas con 50 imágenes remotas abre la vista previa en menos de 150 ms hasta el primer frame (sin esperar a las imágenes). El scroll mantiene el ritmo de frames de la pantalla en `--bench perf`.
- [x] Con la vista previa oculta, editar el Markdown no lanza parseo, layout, descargas ni renders de Mermaid. Sin ningún Markdown en vista previa, los hilos `md-fetch` y de Mermaid no existen.
- [ ] Ninguna descarga, decodificación, parseo ni render de Mermaid ocurre en el hilo de UI. La latencia de tecla a `present` no sube más de un 5 % frente a v1.3.0.
- [ ] `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo build --release` pasan en Windows, Linux y macOS. (Verificados en Windows; Linux y macOS pendientes en CI.)

## Decisiones

- **Sí:** alternar en la misma ventana con `Ctrl+Shift+V`, igual que el SVG de SPEC 23. Lo pidió el usuario; no necesita espacio extra y el coste es el de una sola vista.
- **No:** vista lado a lado con scroll sincronizado. Duplicaría el trabajo de layout mientras se escribe; queda para otra spec si se pide.
- **Sí:** `pulldown-cmark` con GFM. Rust puro, rápido y estándar.
- **Sí:** prosa con los colores del tema de app y código con el tema de código. La vista previa va acorde a lo que eligió el usuario en los dos ajustes.
- **Sí:** solo un subconjunto de HTML (`img`, `br`, alineación, `picture`, `details`). Cubre lo que usan los README reales sin montar un motor HTML.
- **Sí:** imágenes remotas activas por defecto, cargadas por cercanía, con límites y LRU en memoria. Lo pidió el usuario y el coste queda acotado a lo que se ve. `remote_images: false` deja la vista previa sin red.
- **No:** caché de imágenes remotas en disco. Añade gestión de tamaño y caducidad; la LRU en memoria basta para una sesión.
- **Sí:** Mermaid en Rust puro, solo cerca de la vista, con caché y timeout, condicionado a una prueba técnica. Lo pidió el usuario, siempre que no afectara al rendimiento; un motor JavaScript o el navegador integrado costarían mucho más.
  - **Resultado de la prueba técnica (Paso 1, 2026-12-14):** se elige **`mermaid-svg` `0.8.0`** (MIT, Rust puro, edition 2021, compatible con MSRV 1.92). Solo depende de `thiserror` (sin duplicar `fontdb` ni `resvg`), añade ~3,55 MB al binario release (LTO + strip), soporta los 4 tipos mínimos (`flowchart`/`graph`, `sequenceDiagram`, `classDiagram`, `stateDiagram`, más otros 19) en 0,2–1,6 ms por diagrama, expone `Theme` completo con fondo transparente (`bg: "none"`) y rasteriza sin errores con `resvg 0.50`. Descartadas: `mermaid-rs-renderer` `0.3.1` (+5,04 MB, duplica `fontdb 0.23` y tiene ~77 ms de arranque en frío), `merman` `0.12.4` (MSRV 1.95 > 1.92) y `flowmaid` `0.40.2` (GPL-3.0-or-later).
- **No:** Mermaid a través del navegador integrado (WebView y mermaid.js). Exige un WebView fuera de pantalla, unos 3 MB de JavaScript y no existe sin la feature `browser`.
- **Sí:** layout virtualizado por bloque y cacheado por ancho. El coste de un documento largo es el de su pantalla visible, como el visor de código.

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| No hay una crate de Mermaid en Rust puro madura y compatible con MSRV 1.85 | Paso 1 antes que nada. El respaldo es código resaltado, con Mermaid al ROADMAP como desviación aprobada. |
| Las imágenes remotas filtran la IP del usuario al abrir un README | Solo se piden al acercarse a la vista. `markdown.remote_images: false` lo desactiva y se documenta en `docs/editor.md`. |
| Imágenes que llegan tarde mueven el texto mientras se lee | Se reserva el tamaño si se conoce, y si no se compensa el scroll para que el bloque visible no salte. |
| Un Markdown enorme hace lento el reparseo al escribir | Solo se reparsea con la vista previa visible y con debounce. Las versiones viejas se descartan. El código sigue siendo el editor normal. |
| Texto proporcional y wrap en la UI de modo inmediato | El layout se cachea por bloque y ancho, y se invalida solo al reparsear, cambiar de tema o redimensionar. |
| `<details>` o tablas muy anchas rompen el ancho de lectura | Las tablas hacen scroll horizontal propio y `<details>` se pliega por defecto. |

## Qué **no** entra en esta spec

- Vista lado a lado y casillas de tareas interactivas.
- Matemáticas, emojis `:shortcode:` y exportar a HTML/PDF.
- Mermaid más allá de los cuatro tipos mínimos, PlantUML y Graphviz.
- Otros formatos de documento y caché de imágenes en disco.

Cada uno de esos puntos, si entra, irá en su propia spec.
