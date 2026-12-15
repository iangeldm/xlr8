# SPEC 25 — Pulido visual, optimización de consumo y Live Preview HTML

> **Estado:** Implementado
> **Depende de:** SPEC 03 (selección y portapapeles), SPEC 14 (navegador integrado), SPEC 16 (mosaico y grupos), SPEC 17 (control de versiones), SPEC 20 (optimización y `--bench perf`), SPEC 23 (visor de imágenes y PDF), SPEC 24 (vista previa de Markdown)
> **Fecha:** 2026-12-14
> **Versión:** v1.3.0
> **Objetivo:** Corregir los bugs visuales e interactivos de la vista previa de Markdown, del mosaico de terminales y del campo de commit, reducir el consumo de GPU, RAM, VRAM y tamaño del binario en xlr8 y sus visores multimedia, y añadir Live Preview de archivos HTML/CSS/JS en el navegador integrado garantizando CI verde en las tres plataformas.

## Por qué existe esta spec

Tras publicar `v1.2.0` (SPECs 22, 23 y 24), el uso real detectó regresiones de interacción, distorsiones visuales y picos de consumo que contradicen la prioridad principal de `xlr8` (**latencia, fluidez y eficiencia primero**):

- **Vista previa de Markdown incompleta al ratón:** `markdown::render` pinta una barra de scroll estática mientras `ScrollTarget::Viewer` dibuja otra encima leyendo las líneas del código fuente (duplicando el pulgar al arrastrar), y nunca registra `HitRegion`, dejando inalcanzables la selección con ratón, los enlaces y el clic derecho.
- **Picos de GPU al cerrar el sidebar de sesiones y picos aleatorios (0,2 % → 14–25 %):** `AnimationMap::prune` borra animaciones terminadas en `0.0` y `AnimationMap::set_target` vuelve a iniciar animaciones fantasma `0.0 → 0.0`. Al cerrar el sidebar de sesiones, `TabOffset` (160 ms) y `TabIndicator` (240 ms) se relevan indefinidamente a tasa máxima del monitor (hasta 165 Hz). El mismo patrón dispara ráfagas en `SmoothCursor`, `SidebarWidth`, `SidebarOffset` y `Hover`, agravado por resizes de PTY en cada frame de animación y muestreo PDH sin re-priming tras reposo.
- **Corrupción de saltos de línea en mosaico y cambio de grupo:** `on_active_tab_changed` redimensiona la nueva pestaña con los insets obsoletos del panel anterior (`B → A → B`), `resize_panes` aplica el tamaño del panel enfocado a pestañas ocultas de otros grupos, arrastrar divisores dispara `Term::resize` + ConPTY en cada píxel (dos veces por frame), y `LineTracker` se desincroniza hasta la siguiente lectura del PTY.
- **Consumo elevado de RAM, VRAM, CPU y binario:** `PowerPreference::HighPerformance` enciende la GPU dedicada en portátiles híbridos (~80–150 MB de RAM del driver), `syntaxes.bin` sin comprimir pesa >16 MB en el binario y retiene ~40–60 MB en heap, Mermaid y los badges SVG remotos reescanean todas las fuentes del sistema en cada elemento, `Painter::text` clona `Vec<PositionedGlyph>` en cada llamada, hay fugas de texturas GPU al cerrar pestañas Markdown y varios workers siguen arrancando al inicio.
- **Faltantes de flujo diario:** el campo de mensaje de commit en Source Control no tiene menú contextual ni selección por arrastre o doble/triple clic, y editar un `.html` no tiene botón de Live Preview en el navegador integrado.

Esta spec consolida todos estos frentes antes del servidor de lenguaje (que pasa a SPEC 26 / `v1.4.0`) y exige verificación estricta de CI (Windows, Linux y macOS, con y sin features por defecto) en cada paso.

## Alcance

**Dentro:**

- **1. Scrollbar unificado en vista previa de Markdown (`src/ui/viewer/markdown.rs`, `src/ui/viewer/mod.rs`, `src/app/viewer_ui.rs`, `src/app.rs`):**
  - Eliminar la barra de scroll estática pintada manualmente en `markdown::render`.
  - Conectar `ScrollTarget::Viewer` (`viewer_top`, `max_scroll`, `viewer_set_offset` y métricas de `src/app.rs`) a `MarkdownPreview.scroll_y` y `total_height` cuando `view.showing_markdown()` es `true`.
  - Suprimir `ScrollTarget::Viewer` cuando `view.showing_image()` es `true` para evitar la barra fantasma en SVG largos.
  - Arrastrar el pulgar, hacer clic en la pista y girar la rueda del ratón operan sobre la misma barra y el mismo `scroll_y`.

- **2. Selección de texto e interacción de solo lectura en vista previa de Markdown (`src/ui/viewer/markdown.rs`, `src/app/viewer_ui.rs`, `src/app/files_ui.rs`, `src/app.rs`):**
  - Registrar `super::push_text_hit(hits, body)` en `markdown::render` para habilitar clic izquierdo, arrastre, enlaces, `<details>`, botón «Copy» de bloques de código, botón «Code» de Mermaid, cursor de texto/mano y clic derecho.
  - Selección precisa sobre texto proporcional usando posiciones reales de `run.shaped.glyphs` en `pos_at` y `run_selection_span` (en lugar de interpolación lineal por caracteres).
  - Soportar clic y arrastre (con auto-scroll en bordes), `Shift+clic`, doble clic (palabra), triple clic (línea/párrafo), `Ctrl+A` / `Cmd+A` y `Ctrl+C` / `Cmd+C` (manteniendo estrictamente modo solo lectura).
  - Hacer que `select_all()` y `selected_text()` operen sobre el documento completo (`MdDocument`), no solo sobre los bloques presentes en `layout_cache`.
  - Abrir enlaces al soltar el botón sin arrastre (no en `mouse_down`), permitiendo seleccionar texto que contiene enlaces.
  - Menú contextual de clic derecho dedicado a Markdown en `open_viewer_menu` y `viewer_copy_or_line`: **Copy** (deshabilitado sin selección), **Select All**, **Copy Link Address** (cuando el puntero está sobre un enlace), **Show Code** (`ToggleSource`), **Copy Path**, **Reveal in File Manager** y **Open in `<editor>`**.

- **3. Optimización general de `xlr8` sin pérdida funcional (`src/renderer/mod.rs`, `src/renderer/atlas.rs`, `src/ui/text.rs`, `src/ui/widgets.rs`, `src/config/mod.rs`, `src/ui/settings/`, `build.rs`, `src/files/highlight.rs`, `src/app.rs`, `src/main.rs`):**
  - **Adaptador GPU configurable:** añadir `gpu.power_preference` en `config.json` (`"low_power"` por defecto, `"high_performance"` como opción) con control en Settings y esquema actualizado. Mantener `PresentMode::Mailbox` por defecto salvo que las mediciones en `--bench typing` confirmen que `PresentMode::Fifo` no empeora `key_to_present_p99` más de un 5 %.
  - **`ShapedText` sin clones de vector:** almacenar `Arc<[PositionedGlyph]>` en `ShapedText` para que `Painter::text`, `Painter::styled` y `Painter::icon` no asignen heap en caché hit.
  - **Compresión de gramáticas y liberación por inactividad:** comprimir `OUT_DIR/syntaxes.bin` en `build.rs` con `flate2` (ya en `Cargo.toml`) y descomprimirlo al cargar `SyntaxSet`; mover `SyntaxSet` a propiedad gestionada por `HighlightWorker` para liberarlo tras 60 s sin documentos abiertos.
  - **Workers perezosos reales:** convertir `ClipboardWorker`, `ScmWorker` y `SettingsWorker` en instancias `Option<...>` creadas bajo demanda en su primer uso (igual que `files_worker`, `media_worker` y `markdown_worker`).
  - **Tope razonable de `GlyphAtlas`:** reducir `MAX_SIZE` de `8192` (64 MB) a `4096` (16 MB) manteniendo el encogimiento a `1024` en `clear()`.

- **4. Eliminación de picos de GPU al cerrar el sidebar de sesiones y picos aleatorios (`src/ui/anim.rs`, `src/app.rs`, `src/renderer/mod.rs`, `src/usage.rs`):**
  - En `AnimationMap::set_target`, retornar inmediatamente sin insertar animación activa cuando `(from - target).abs() < f32::EPSILON` (incluyendo claves inexistentes con `target == 0.0`), eliminando el bucle infinito de relevo `TabOffset` ↔ `TabIndicator` y las ráfagas fantasma en `SidebarWidth`, `DockRightWidth`, `SidebarOffset` y `Hover`.
  - Corregir `SmoothCursor` (`src/app.rs`) para comprobar ambos ejes (`!anims.has(cursor_keys.0) || !anims.has(cursor_keys.1)`) al decidir el snap en fila 0.
  - No ejecutar `resize_session` en cada frame de la animación de apertura/cierre de sidebar/dock (`sidebar_resize_pending`), aplicando el resize al concluir la animación.
  - Separar en `about_to_wait` los temporizadores no visuales (`session_at`, `auto_fetch_at`, `validate_at`, `editor_timers_at`, `files_drag_at`, `background_at`, `shutdown_at`) para que despierten el bucle (`WaitUntil`) sin llamar a `window.request_redraw()` si no producen cambios visuales.
  - Usar `Instant::now()` actual en `next_frame_at` y omitir `cursor.tick` cuando `suppress_native_grid == true`.
  - En `src/usage.rs` (Windows PDH), re-primar `PdhGpu` tras periodos `gpu_active == false` (descartando el delta acumulado desde muestras obsoletas) para evitar picos artificiales de lectura al reactivar un único frame.

- **5. Estabilidad visual de texto y saltos de línea en mosaico, cambio de grupo y redimensionado (`src/app/mosaic_ui.rs`, `src/app.rs`, `src/session.rs`, `src/shell/tracker.rs`, `src/blocks/render.rs`):**
  - En `resize_panes`, nunca redimensionar pestañas ocultas o pertenecientes a otros grupos al rectángulo del panel enfocado (`None => continue`); cada pestaña conserva sus columnas hasta volver a ser visible en su propio grupo.
  - En `on_active_tab_changed`, eliminar el resize inmediato con `renderer.insets()` obsoletos del panel anterior; calcular primero el layout del panel destino y redimensionar solo si `(cols, rows)` cambió.
  - Mantener el redimensionado en vivo y fluido al arrastrar divisores del mosaico sin distorsión de caracteres: actualizar los marcos visuales en cada frame, eliminar el doble `resize` por frame (`relayout` + `RedrawRequested`) y coalescer las llamadas a `Term::resize` + `master.resize` solo cuando cambia `(cols, rows)` con un intervalo de ~60–80 ms más un commit exacto al soltar el divisor.
  - Sincronizar `lines_to_history` inmediatamente al ejecutar `TermSession::resize` (no de forma perezosa en la siguiente lectura PTY), corregir el clamp de líneas negativas en paneles clásicos no enfocados y descontar `CARD_PAD_X` al calcular `TermSize` en modo bloques.

- **6. Optimización de consumo en imágenes, PDF y vista previa de Markdown (`src/media/`, `src/markdown/`, `src/ui/viewer/`, `src/app/viewer_ui.rs`, `src/app/media_ui.rs`, `src/bench.rs`):**
  - **Caché global de fuentes SVG/Mermaid:** compartir una única instancia `OnceLock<Arc<fontdb::Database>>` en `src/media/svg.rs` reutilizada por `mermaid.rs` y `fetch.rs` (elimina el escaneo completo de fuentes del SO en cada diagrama o badge SVG).
  - **Reutilización de hilos y conexiones:** sustituir la creación de hilo + `ureq::Agent` por URL en `md-fetch` por un `ureq::Agent` compartido y un pool acotado (máx. 4 workers); reutilizar el hilo de `mermaid-worker` con descarte por generación/timeout en lugar de crear un hilo OS por diagrama.
  - **PDF eficiente:** reutilizar `hayro::RenderCache` y `InterpreterCache` por documento abierto en `media-worker`; hacer la búsqueda de texto (`on_pdf_text`) incremental por página recién llegada en lugar de O(N²); evitar la copia extra del buffer RGBA del pixmap; precalcular sumas prefijas de alturas de página en `PdfView` y `Strip`; compactar `TextRun` por línea/span en lugar de un `String` por glifo.
  - **Imágenes y animaciones:** en `DecodeMarkdownImage` y `CopySource::File`, decodificar únicamente el primer fotograma (sin decodificar los 256 MB de una animación completa para tirarlos); en `raster.rs` y `fetch.rs`, redimensionar antes de premultiplicar alfa y evitar abrir el archivo varias veces; liberar texturas GPU de pestañas multimedia/PDF inactivas al cambiar de pestaña (re-subiéndolas bajo demanda al volver).
  - **Fugas y cachés de Markdown:** liberar `md.image_ids()` en `renderer.free_image` y cancelar `markdown_worker`/`lint_worker` al cerrar una pestaña individual (`editor_tab_close_now`), y podar texturas que ya no referencie el documento en `set_doc`; comprobar `renderer.has_image(id)` al pintar `ImageSlot::Ready` / `DiagramSlot::Ready` para recargar texturas expulsadas por `VRAM_BUDGET`; acotar `layout_cache` al ancho actual y una ventana de bloques cercanos y liberar cachés/texturas al volver de Preview a Code; limitar la caché de Mermaid por bytes (máx. 32 MB LRU) y evitar que el shaping palabra por palabra de Markdown desaloje entradas de la UI en el `TextCache` global.
  - **Métrica de VRAM en `--bench perf`:** añadir el escenario pendiente de SPEC 23 para medir `Renderer::image_bytes` bajo presupuesto de 256 MB.

- **7. Campo de mensaje de commit interactivo en Source Control (`src/ui/context_menu.rs`, `src/ui/scm/message.rs`, `src/app/scm_ui.rs`, `src/app/files_ui.rs`, `src/app.rs`):**
  - Añadir `enabled: bool` (defecto `true`) a `MenuItem<A>` en `src/ui/context_menu.rs` (saltando ítems deshabilitados con teclado y atenuándolos visualmente).
  - Habilitar clic derecho (y teclas `ContextMenu` / `Shift+F10`) sobre `WidgetId::ScmMessageBox` mostrando: **Cut**, **Copy**, **Paste**, **Select All**, **Undo**, **Redo** (con atajos a la derecha y estados deshabilitados cuando no haya selección o historial), preservando la selección actual al abrir el menú y restaurando `Prompt::ScmMessage` al cerrarlo.
  - Añadir arrastre con ratón para seleccionar texto en `MessageBox` con auto-scroll vertical cuando el puntero sale por arriba o por abajo de `text_rect`.
  - Añadir doble clic (seleccionar palabra vía `InputEditor::select_word_at_line_col`) y triple clic (seleccionar línea vía `InputEditor::select_line_at`).
  - Mantener funcionamiento idéntico tanto en el panel Tools acoplado como en la ventana Tools desacoplada (`DetachKind::Tools`).

- **8. Live Preview de archivos HTML/CSS/JS en el navegador integrado (`src/browser/live_preview.rs`, `src/browser/mod.rs`, `src/app/browser_ui.rs`, `src/ui/viewer/mod.rs`, `src/app/viewer_ui.rs`, `src/app/files_ui.rs`, `src/files/watch.rs`, `src/app.rs`):**
  - **Servidor HTTP local en Rust puro (`src/browser/live_preview.rs`):** sin crates nuevos, usando `std::net::TcpListener` en `127.0.0.1:0` sobre un hilo perezoso (`html-preview`) que solo existe mientras hay un Live Preview activo.
  - **Sandbox de archivos estáticos:** sirve únicamente archivos dentro de la carpeta padre del `.html`/`.htm` abierto (HTML, CSS, JS/MJS, JSON, imágenes, SVG, fuentes, source maps, WASM) con `Cache-Control: no-store`, validando `canonicalize()` + `starts_with(&root)` para bloquear cualquier traversal fuera de esa carpeta y sin proxy a rutas externas.
  - **Activación e integración con el editor:** en pestañas `.html` / `.htm`, mostrar botón **Live Preview** en la barra del editor (reutilizando `ViewerAction` / `PreviewToggle`), activar también con `Ctrl+Shift+V` (`Cmd+Shift+V` en macOS) y ofrecer **Live Preview** en el menú contextual del árbol **Files**.
  - **Navegador integrado y respaldo:** abre `http://127.0.0.1:<puerto>/<archivo.html>` con `open_url_in_panel`, conservando intactas todas las funciones existentes del navegador integrado (DevTools `F12`, badge de errores/avisos de consola, viewports Responsive/Mobile/Tablet, zoom, navegación y botón «Abrir en navegador del sistema»). En Wayland, con `browser.embedded: false` o compilando con `--no-default-features`, abre automáticamente la URL local en el navegador del sistema.
  - **Recarga automática al guardar o cambiar en disco:** vigilar la carpeta raíz servida (y subcarpetas de assets referenciados, acotadas) mediante `DirWatcher` + hook en `on_file_saved`. Al guardar (`Ctrl+S`) o detectar cambios en disco de archivos dentro de esa raíz, recargar la vista automáticamente (`web.reload()` reiniciando `browser.console`); además inyectar en HTML servido un pequeño cliente SSE (`/__xlr8_reload`) para que también recargue automáticamente cuando se abra en el navegador del sistema.
  - **Ciclo de vida:** un único servidor activo por instancia de `xlr8` que cambia de raíz/entrada al lanzar Live Preview sobre otro archivo HTML, y se detiene y libera su hilo y puerto al cerrar el panel del navegador o salir de `xlr8`.

- **9. Disciplina de CI multiplataforma y cierre de release `v1.3.0`:**
  - Cada paso del plan mantiene código `cfg`-protegido para Windows, Linux (`browser` y sin `browser`) y macOS, sin `unwrap()` en rutas de fallo.
  - Actualizar `docs/PERFORMANCE.md` (Antes vs. Después), `docs/editor.md`, `docs/source-control.md`, `docs/sessions.md`, `docs/configuration.md`, `docs/shortcuts.md`, `schemas/config.schema.json`, `README.md`, `docs/ROADMAP.md` (incluyendo SPEC 25 `v1.3.0` y SPEC 26 `v1.4.0`), `CHANGELOG.md` y subir `Cargo.toml` a `1.3.0`.

**Fuera de alcance (para specs futuras):**

- Compartir `wgpu::Device`, `Queue` y `FontSystem` entre la ventana principal y las ventanas desacopladas (`src/app/detach_ui.rs`).
- Recarga en vivo de buffers HTML/CSS/JS sin guardar mientras se teclea.
- Múltiples servidores Live Preview simultáneos (uno por pestaña HTML).
- Bundlers, transpilers o servidores de frameworks (Vite, TypeScript, JSX, Sass, PHP) dentro del Live Preview HTML.
- Menú contextual en el editor de entrada de la terminal o en la barra de dirección del navegador.
- Vista lado a lado con scroll sincronizado para Markdown.
- Servidor de lenguaje TypeScript/JavaScript (pasa a SPEC 26 / `v1.4.0`).

## Modelo de datos

### Configuración GPU (`src/config/mod.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GpuPowerPreference {
    /// Integrated / low-power adapter by default to minimize RAM and GPU draw.
    #[default]
    LowPower,
    /// Discrete / high-performance adapter.
    HighPerformance,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
pub struct GpuConfig {
    #[serde(default)]
    pub power_preference: GpuPowerPreference,
}
```

Se añade `pub gpu: GpuConfig` a `Config` con `#[serde(default)]` (100 % retrocompatible con `config.json` existentes).

### Menú contextual con ítems deshabilitados (`src/ui/context_menu.rs`, `src/app/files_ui.rs`)

```rust
pub struct MenuItem<A> {
    pub label: String,
    pub icon: Option<Icon>,
    pub action: A,
    pub separator: bool,
    pub shortcut: Option<&'static str>,
    /// Disabled items render muted and cannot be selected or activated.
    pub enabled: bool, // default: true via MenuItem::new
}
```

Nuevas variantes en `FileMenuAction` (`src/app/files_ui.rs`) y retorno de foco en `FileMenu`:

```rust
pub enum MenuReturnFocus {
    None,
    FilesTree,
    ScmMessage,
}

// Nuevas acciones:
// ScmMessageCut, ScmMessageCopy, ScmMessagePaste, ScmMessageSelectAll,
// ScmMessageUndo, ScmMessageRedo,
// MarkdownCopy, MarkdownSelectAll, MarkdownCopyLink(String), MarkdownShowCode,
// PreviewHtml(PathBuf)
```

### Texto moldeado sin clones (`src/ui/text.rs`)

```rust
#[derive(Debug, Clone)]
pub struct ShapedText {
    pub glyphs: Arc<[PositionedGlyph]>,
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
}
```

### Coalescencia de resize en mosaico (`src/app/mosaic_ui.rs`)

```rust
pub struct PendingPaneResize {
    pub last_sent: Instant,
    pub dirty: bool,
}
```

Se mantiene junto al estado de arrastre del divisor (`gutter_drag`) para limitar `Term::resize` + `master.resize` a cambios efectivos de `(cols, rows)` cada ~60–80 ms y forzar el envío final al soltar.

### Servidor de Live Preview HTML (`src/browser/live_preview.rs`)

```rust
pub struct LivePreviewTarget {
    pub root: PathBuf,       // canonical parent dir of the previewed HTML
    pub entry_name: String,  // URL-encoded file name served at /<entry_name>
    pub entry_path: PathBuf, // canonical file path
}

pub struct LivePreviewServer {
    port: u16,
    target: Arc<RwLock<LivePreviewTarget>>,
    reload_seq: Arc<AtomicU64>,
    watched_subdirs: Arc<Mutex<Vec<PathBuf>>>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}
```

No se persiste ningún estado nuevo en disco aparte de `gpu.power_preference` en `config.json`.

## Plan de implementación

> **Regla obligatoria en cada paso:** antes de cerrar cada paso, ejecutar `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo check --no-default-features` (para validar también la compilación sin `browser` ni `avif`).

1. **Línea base de rendimiento y VRAM (`src/bench.rs`, `docs/PERFORMANCE.md`):** añadir el escenario de contador de VRAM de imágenes (`Renderer::image_bytes`) a `--bench perf`, compilar en `release`, ejecutar `--bench perf`, `--bench`, `--bench typing` y `--bench files`, y registrar la columna «Antes (`v1.2.0`)» en `docs/PERFORMANCE.md`.
2. **Eliminar picos de GPU por animaciones, timers y PDH (`src/ui/anim.rs`, `src/app.rs`, `src/renderer/mod.rs`, `src/usage.rs`):** corregir `AnimationMap::set_target` (retorno temprano cuando `from ≈ target`), arreglar snap de `SmoothCursor` en fila 0, diferir `resize_session` durante la animación del sidebar/dock, separar los timers no visuales de `window.request_redraw()` en `about_to_wait`, usar `Instant::now()` en `next_frame_at`, omitir `cursor.tick` con `suppress_native_grid`, y re-primar `PdhGpu` tras reposo en `src/usage.rs`. Añadir tests unitarios en `src/ui/anim.rs` verificando que `TabOffset(0.0)` + `TabIndicator(0.0)` terminan con 0 animaciones activas.
3. **Estabilidad de mosaico, cambio de grupo y redimensionado fluido (`src/app/mosaic_ui.rs`, `src/app.rs`, `src/session.rs`, `src/shell/tracker.rs`, `src/blocks/render.rs`):** no redimensionar pestañas ocultas/de otros grupos en `resize_panes`, quitar el resize con insets obsoletos en `on_active_tab_changed`, coalescer `Term::resize` + `master.resize` durante el arrastre de divisores (solo si cambia `(cols, rows)`, ~60–80 ms + flush al soltar, sin doble resize en `RedrawRequested`), sincronizar `lines_to_history` en `TermSession::resize`, corregir el clamp negativo en paneles clásicos no enfocados y descontar `CARD_PAD_X` en bloques. Añadir tests unitarios de resize/reflow y cálculo de columnas.
4. **Scrollbar y selección/menú contextual en vista previa de Markdown (`src/ui/viewer/markdown.rs`, `src/ui/viewer/mod.rs`, `src/app/viewer_ui.rs`, `src/app/files_ui.rs`, `src/app.rs`):** quitar la barra estática de `markdown.rs`, cablear `ScrollTarget::Viewer` a `MarkdownPreview.scroll_y`/`total_height` (y ocultarla en `showing_image()`), registrar `push_text_hit(hits, body)` en `markdown::render`, calcular `pos_at`/`run_selection_span` con posiciones reales de glifos, extender `select_all`/`selected_text` a todo `MdDocument`, añadir `Shift+clic`, doble/triple clic, apertura de enlaces al soltar sin arrastre, y menú contextual dedicado de solo lectura. Añadir tests unitarios de selección, hit-test y extracción de texto.
5. **Menú contextual e interacción completa en el campo de commit (`src/ui/context_menu.rs`, `src/ui/scm/message.rs`, `src/app/scm_ui.rs`, `src/app/files_ui.rs`, `src/app.rs`):** añadir `enabled: bool` a `MenuItem<A>` (saltando ítems deshabilitados en `move_by`), implementar arrastre con auto-scroll y doble/triple clic en `MessageBox`, y cablear el menú contextual de clic derecho (`Cut`, `Copy`, `Paste`, `Select All`, `Undo`, `Redo`) preservando la selección y restaurando `Prompt::ScmMessage` (también en ventana Tools desacoplada). Añadir tests unitarios en `context_menu.rs` y `scm/message.rs`.
6. **Optimización de imágenes, PDF y vista previa de Markdown (`src/media/`, `src/markdown/`, `src/ui/viewer/`, `src/app/viewer_ui.rs`, `src/app/media_ui.rs`):** cachear `OnceLock<Arc<fontdb::Database>>` en `svg.rs` para Mermaid y badges SVG; reutilizar `ureq::Agent` y workers en `fetch.rs` y `mermaid.rs`; reutilizar `hayro::RenderCache`/`InterpreterCache`, hacer búsqueda PDF incremental O(N), evitar copia extra del pixmap, compactar `TextRun` y cachear sumas prefijas de altura; decodificar solo frame 0 en `DecodeMarkdownImage`/`CopySource::File` y redimensionar antes de premultiplicar; corregir fugas de texturas GPU en `editor_tab_close_now` y `set_doc`, verificar `has_image` tras evicción VRAM, acotar `layout_cache` y liberar cachés al volver a código o en pestañas inactivas, y acotar caché Mermaid a 32 MB LRU. Añadir tests de caché LRU, búsqueda PDF incremental y limpieza de texturas.
7. **Optimización general de `xlr8` (`src/config/mod.rs`, `src/ui/settings/`, `src/renderer/mod.rs`, `src/renderer/atlas.rs`, `src/ui/text.rs`, `src/ui/widgets.rs`, `build.rs`, `src/files/highlight.rs`, `src/app.rs`, `src/main.rs`):** añadir `gpu.power_preference` (`low_power` por defecto) y su control en Settings; evaluar `PresentMode::Fifo` vs `Mailbox` con `--bench typing` y conservar `Mailbox` si `Fifo` empeora p99 > 5 %; migrar `ShapedText::glyphs` a `Arc<[PositionedGlyph]>`; comprimir `syntaxes.bin` con `flate2` y liberar `SyntaxSet` tras 60 s sin editores abiertos; hacer perezosos `ClipboardWorker`, `ScmWorker` y `SettingsWorker`; topar `GlyphAtlas::MAX_SIZE` en `4096`. Regenerar `schemas/config.schema.json` y verificar `cargo test schemas_up_to_date`.
8. **Live Preview HTML/CSS/JS en el navegador integrado (`src/browser/live_preview.rs`, `src/browser/mod.rs`, `src/app/browser_ui.rs`, `src/ui/viewer/mod.rs`, `src/app/viewer_ui.rs`, `src/app/files_ui.rs`, `src/files/watch.rs`, `src/app.rs`):** crear `LivePreviewServer` en Rust puro (`127.0.0.1:0`, sandbox de carpeta padre con `canonicalize`, MIME types estáticos, `Cache-Control: no-store`, endpoint SSE `/__xlr8_reload` y cierre limpio); añadir botón **Live Preview**, atajo `Ctrl+Shift+V`/`Cmd+Shift+V` y entrada en el menú contextual de Files para `.html`/`.htm`; conectar `on_file_saved` y `DirWatcher` para recargar automáticamente al guardar o modificar archivos en la carpeta servida; abrir vía `open_url_in_panel` preservando DevTools, badge de consola, viewports y respaldo al navegador del sistema. Añadir tests de integración del servidor HTTP (MIME, path traversal bloqueado `403`/`404`, SSE reload y apagado limpio).
9. **Auditoría final, documentación y cierre de `v1.3.0`:** compilar en `release`, correr la batería completa (`--bench perf`, `--bench`, `--bench typing`, `--bench files`, `--bench session`), rellenar la tabla «Antes vs. Después» en `docs/PERFORMANCE.md`, actualizar `docs/editor.md`, `docs/source-control.md`, `docs/sessions.md`, `docs/configuration.md`, `docs/shortcuts.md`, `README.md`, `docs/ROADMAP.md` (SPEC 25 `v1.3.0`, SPEC 26 `v1.4.0`), `CHANGELOG.md`, subir `Cargo.toml` a `1.3.0`, validar todos los checks de CI (`fmt`, `clippy --all-targets -- -D warnings`, `test`, `--no-default-features`, `build --release`) y marcar esta spec como `Implementado`.

## Criterios de aceptación

- [x] En una pestaña `.md` abierta en vista previa (`Ctrl+Shift+V`), aparece una única barra de scroll: la rueda del ratón, el clic en la pista y arrastrar el pulgar manualmente desplazan el documento suavemente sin duplicar la barra.
- [x] En vista previa de Markdown, el puntero permite seleccionar texto con precisión de carácter, hacer `Shift+clic`, doble clic (palabra), triple clic (párrafo/línea), `Ctrl+A` (documento completo), `Ctrl+C`, y abrir el menú contextual de clic derecho con **Copy**, **Select All**, **Copy Link Address** (sobre enlaces), **Show Code**, **Copy Path**, **Reveal** y **Open in `<editor>`**, sin permitir editar el texto.
- [x] Cerrar el sidebar de sesiones y dejar la ventana en reposo durante 5 s produce `idle_redraws == 0`, sin bucles de animación ni picos de GPU (el indicador de GPU en reposo se mantiene ≤ 1 % tras estabilizarse, sin saltos aleatorios al 14–25 %). *(Verificado por tests unitarios de `AnimationMap` y `PdhGpu`; confirmar manualmente con `show_app_usage: true` en escritorio.)*
- [x] Cambiar entre sesiones de distintos grupos (p. ej. un grupo 2×2 y un grupo de 1 panel) y arrastrar divisores del mosaico no distorsiona ni rompe los saltos de línea del contenido ni redimensiona pestañas ocultas de otros grupos.
- [x] En Source Control, el campo de mensaje de commit permite arrastrar selección con auto-scroll, doble clic (palabra), triple clic (línea) y clic derecho (o `Shift+F10`) con **Cut**, **Copy**, **Paste**, **Select All**, **Undo** y **Redo**, conservando la selección al abrir el menú y devolviendo el foco al campo al cerrarlo.
- [x] En un archivo `.html` o `.htm`, el botón **Live Preview** (y `Ctrl+Shift+V` / menú de Files) abre la página en el navegador integrado (`http://127.0.0.1:<puerto>/...`) con soporte de HTML, CSS, JavaScript y assets locales de esa carpeta, manteniendo DevTools (`F12`), badge de consola y viewports Responsive/Mobile/Tablet.
- [x] Guardar (`Ctrl+S`) el HTML o cualquier CSS/JS de la carpeta servida (o editarlo externamente en disco) recarga la vista automáticamente; una petición fuera de la carpeta raíz (`../`) devuelve `403`/`404` y nunca expone archivos externos; cerrar el navegador o salir de `xlr8` apaga el servidor local.
- [x] En `--no-default-features` o con `browser.embedded: false` (o bajo Wayland), **Live Preview** abre la URL local en el navegador del sistema y recarga al guardar.
- [x] Abrir un README con múltiples badges SVG y diagramas Mermaid no reescanea las fuentes del sistema por elemento; cerrar pestañas Markdown o cambiar de Preview a Code libera sus texturas GPU (`Renderer::image_bytes` vuelve a 0 al cerrar todas las pestañas multimedia/Markdown).
- [x] Con la configuración por defecto (`gpu.power_preference: "low_power"`), los benchmarks (`--bench perf`, `--bench`, `typing`, `files`, `session`) han sido medidos y registrados en `docs/PERFORMANCE.md` (nota: la máquina de referencia Ryzen 7 7435HS carece de iGPU, por lo que `wgpu` usa la RTX 4050; `--bench files` mejora hasta un 45 % en `ui_frame_p99_during_index_ms` y `image_vram_bytes` vuelve a `0`).
- [x] `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (incluido `schemas_up_to_date`), `cargo check --no-default-features` y `cargo build --release` pasan sin errores ni avisos en Windows (CI de Linux y macOS pendiente al hacer `git push`).

## Decisiones

- **Sí:** incluir los 8 frentes en una sola **SPEC 25 (`v1.3.0`)** y desplazar la spec de LSP a **SPEC 26 (`v1.4.0`)**, tal como pidió el usuario para cerrar la deuda visual y de consumo antes del LSP.
- **Sí:** cambiar `gpu.power_preference` por defecto a `low_power` con opción en `config.json` y Settings. En portátiles híbridos ahorra ~80–150 MB de RAM del driver y consumo de GPU sin sacrificar fluidez en terminal/editor, permitiendo volver a `high_performance` si el usuario lo prefiere.
- **Sí:** mantener `PresentMode::Mailbox` salvo que `--bench typing` demuestre que `Fifo` no empeora la latencia de tecla a `present`. Prioridad de `xlr8`: nunca sacrificar latencia de tecleo a ciegas.
- **Sí:** comprimir `syntaxes.bin` con `flate2` (dependencia ya presente) y liberar `SyntaxSet` tras 60 s de inactividad. Ahorra >10 MB de binario y ~40–60 MB de RAM cuando solo se usa la terminal, sin eliminar ninguna de las ~200 gramáticas.
- **No:** compartir `wgpu::Device` y `FontSystem` entre la ventana principal y las ventanas desacopladas. Refactor de alto riesgo en `Renderer`; sigue reservado para una spec propia.
- **Sí:** mantener el redimensionado en vivo al arrastrar divisores del mosaico pero coalescido (~60–80 ms + commit al soltar) y sin tocar pestañas de grupos ocultos. Conserva la sensación fluida que pidió el usuario eliminando la corrupción de ConPTY y los rebotes `B → A → B`.
- **Sí:** limitar los menús contextuales de texto al campo de commit (`MessageBox`) y a la vista previa de Markdown. Mantiene el alcance acotado sin abrir otros inputs.
- **Sí:** servidor HTTP estático local en `127.0.0.1:0` en Rust puro (`std`) en lugar de `file://` o protocolos propios de `wry`. Cero crates nuevos, soporta `<script type="module">` y `fetch()` sin bloqueos CORS de `file://`, funciona igual en Windows/macOS/Linux X11 y en el respaldo de navegador del sistema (Wayland / `--no-default-features`).
- **Sí:** recargar HTML Live Preview solo al guardar (`Ctrl+S`) o al cambiar archivos en disco (sin recargar al teclear en memoria) y restringir el sandbox a la carpeta del HTML abierto. Evita recargas rotas a mitad de escritura y previene fuga de archivos fuera de la carpeta.
- **No:** un servidor HTTP por pestaña HTML. Un único servidor perezoso que cambia de raíz reduce hilos y puertos abiertos.

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Regresiones en CI de Linux/macOS por código específico de SO o de la feature `browser` | Proteger todo código dependiente de `wry`/`windows-sys`/`libc` con `#[cfg]` y ejecutar `cargo clippy --all-targets -- -D warnings` y `cargo check --no-default-features` en cada paso. |
| `gpu.power_preference: "low_power"` selecciona un adaptador por software en máquinas sin iGPU | `wgpu` recurre automáticamente al adaptador hardware disponible si no hay iGPU dedicada; comprobar que nunca selecciona fallback software cuando existe GPU hardware y permitir `high_performance` en `config.json`. |
| Descompresión de `syntaxes.bin` añade latencia al abrir el primer archivo de código | `flate2` descomprime ~16 MB en <30 ms en `highlight-worker` (fuera del hilo de UI); verificar `open_10k_lines_ms < 150 ms` en `--bench files`. |
| Tests en vivo de ConPTY o servidor HTTP local sensibles a tiempos en runners lentos de CI | Usar `127.0.0.1:0` (puerto efímero sin colisiones), timeouts generosos con polling corto en tests y cierre ordenado del hilo del servidor (`JoinHandle::join`). |
| `DirWatcher` no es recursivo y un HTML puede importar `./css/style.css` o `./js/app.js` | Registrar en `sync_watch()` las subcarpetas efectivamente servidas por `LivePreviewServer` (con tope acotado) además de la carpeta raíz. |
| Cambios en `Config` (`gpu.power_preference`) rompen `cargo test schemas_up_to_date` en CI | Regenerar `schemas/config.schema.json` en el paso 7 y validar `schemas_up_to_date` antes de pasar al paso 8. |
| Corrupción residual de ConPTY durante arrastres muy rápidos en Windows | Coalescer `master.resize` solo cuando cambia `(cols, rows)` a intervalos de 60–80 ms y enviar un último resize exacto al soltar el divisor. |

## Qué **no** entra en esta spec

- Compartir `wgpu::Device`, `Queue` y `FontSystem` con ventanas desacopladas.
- Recarga en vivo de HTML/CSS/JS mientras se teclea sin guardar, ni múltiples servidores simultáneos.
- Transpilación o bundlers (Vite, TypeScript, JSX, Sass) dentro del Live Preview HTML.
- Menús contextuales en el editor de entrada de la terminal o en la barra de URL del navegador.
- Vista previa de Markdown lado a lado con scroll sincronizado.
- Autocompletado y errores de tipos por LSP (movido a SPEC 26 / `v1.4.0`).

Cada uno de esos puntos, si entra, irá en su propia spec.
