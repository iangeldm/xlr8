# SPEC 23 — Visor de imágenes, SVG y PDF con panel de detalles

> **Estado:** Implementado
> **Depende de:** SPEC 02 (motor de render GPU), SPEC 13 (visor), SPEC 18 (editor con pestañas), SPEC 20 (rendimiento), SPEC 22 (editor y alternancia de vista)
> **Fecha:** 2026-12-13
> **Versión:** v1.2.0
> **Objetivo:** Abrir imágenes (PNG, JPG, GIF, WebP, BMP, ICO, AVIF, SVG) y PDF desde Files en la misma ventana de archivo, con zoom, animación, navegación de páginas, selección y búsqueda de texto en PDF y un panel lateral de detalles (dimensiones, peso, formato, EXIF, metadatos del PDF).

## Por qué existe esta spec

Es la segunda de las tres specs que salieron de la petición original (ver SPEC 22).
Hoy, al pulsar una imagen o un PDF en Files, la ventana muestra «Binary file» (`OpenError::Binary`).
El usuario quiere verlos ahí mismo, con información útil del archivo.

xlr8 no tiene primitiva de imágenes RGBA en el renderer (lo apuntó SPEC 13 en el ROADMAP). Esta spec la crea.

Prioridad de xlr8: decodificar, rasterizar y extraer texto nunca ocurre en el hilo de UI.
Las texturas solo viven en VRAM mientras su pestaña está visible.
Las animaciones solo programan frames mientras se ven.
En reposo, la CPU se queda en 0 %.

## Alcance

**Dentro:**

- **Primitiva de imágenes en el renderer** (`src/renderer/image.rs`, `src/renderer/shaders/`):
  - Un pipeline de quads texturizados (RGBA8 sRGB, premultiplicado) que se dibuja en la capa de UI, con recorte (`clip`) y filtrado lineal (con *nearest* cuando el zoom es ≥ 400 %, para ver los píxeles).
  - Las texturas se identifican con `ImageId` y se suben desde el hilo de UI con `queue.write_texture` a partir de buffers ya decodificados. Una imagen mayor que `max_texture_dimension_2d` del adaptador se reduce en el worker.
  - **Presupuesto de VRAM:** 256 MB para todas las imágenes. Al pasarlo se liberan las texturas de las pestañas no visibles, empezando por la menos reciente.
  - Esta primitiva la reutiliza SPEC 24 para las imágenes del Markdown.

- **Hilo `media-worker`** (`src/media/worker.rs`):
  - Se crea de forma perezosa al abrir el primer archivo multimedia y bloquea en `recv()` cuando no hay trabajo.
  - Decodifica imágenes, rasteriza SVG y páginas de PDF, extrae texto de PDF y lee metadatos.
  - Cada petición lleva `DocId` y número de petición. Las respuestas de pestañas cerradas o de peticiones viejas se descartan.
  - Abrir un archivo de otra pestaña no espera a que termine el trabajo de la anterior: se cancela por bandera la tarea en curso de una pestaña cerrada.

- **Detección del tipo de archivo** (`src/files/document.rs`, `src/media/mod.rs`):
  - Por *magic bytes* de los primeros 512 bytes, con la extensión como respaldo: PNG, JPEG, GIF, WebP, BMP, ICO, AVIF (`ftypavif`/`ftypavis`), SVG (`.svg`/`.svgz` o raíz `<svg`) y PDF (`%PDF-`).
  - Un archivo de esos tipos abre un visor multimedia en vez de `OpenError::Binary`. El resto de binarios siguen igual que hoy.

- **Visor de imágenes** (`src/ui/viewer/media.rs`):
  - Se abre en la misma ventana de archivo, como una pestaña más del editor (SPEC 18), con su icono en la pestaña.
  - **Formatos ráster:** PNG, JPG, GIF, WebP, BMP e ICO con el crate `image` (Rust puro). Para ICO se muestra la mayor resolución contenida.
  - **AVIF:** se decodifica con `dav1d` a través de la feature `avif-native` de `image`, con `dav1d` compilado y enlazado estáticamente en los tres SO. Si el binario se compiló sin la feature `avif`, AVIF muestra solo los detalles de la cabecera y «Open with system viewer».
  - **Orientación EXIF:** se aplica al mostrar (las fotos verticales salen derechas).
  - **Animación:** GIF y WebP animados se reproducen con las duraciones de cada fotograma. Los fotogramas se decodifican en el worker, con un límite de 256 MB por animación (si se pasa, solo el primer fotograma y un aviso en detalles). El temporizador de animación solo corre mientras la pestaña está visible y la ventana no está minimizada. Un botón de pausa/reproducir está en la barra del visor.
  - **Controles:**
    - Al abrir, la imagen llena el visor (las pequeñas se ven ampliadas).
    - `Ctrl+rueda` o `Ctrl++`/`Ctrl+-` hacen zoom alrededor del puntero (10 %–3 200 %).
    - `Ctrl+0` vuelve a ajustar y `Ctrl+1` pone el 100 %.
    - Arrastrar con el ratón o con la rueda desplaza la imagen cuando no cabe.
    - El zoom actual se ve en la barra del visor.
  - **Fondo:** cuadros grises para ver la transparencia, con el tono según el modo claro u oscuro.
  - **Estados:** «Decoding…» con spinner mientras el worker trabaja. Un error de decodificación muestra el mensaje y «Open with system viewer». Las imágenes de más de 200 MP no se decodifican: muestran sus detalles y ese mismo botón.

- **SVG con alternancia de vista** (`src/ui/viewer/media.rs`):
  - Se rasteriza con `resvg`/`usvg` (Rust puro) al tamaño mostrado por el zoom, en el worker y con debounce de 100 ms tras cambiar el zoom. La versión anterior sigue a la vista, escalada, mientras llega la nueva.
  - Abre por defecto en vista de imagen.
  - `Ctrl+Shift+V` (acción `viewer_toggle_preview`, compartida con SPEC 24) alterna entre imagen y código. El código es el editor de SPEC 22, con resaltado XML y edición. Un botón en la barra del visor hace lo mismo.
  - Al volver a la imagen tras editar, se rasteriza el buffer en memoria (no hace falta guardar).
  - La vista elegida se recuerda por pestaña en memoria.

- **Visor de PDF** (`src/ui/viewer/pdf.rs`, `src/media/pdf.rs`):
  - Render en **Rust puro**. La crate se elige en el paso 1 (candidata: `hayro`) y debe compilar con MSRV 1.92, tener licencia MIT/Apache y no depender de C.
  - **Scroll continuo** de páginas, una debajo de otra. Solo se rasterizan las páginas visibles y una más por arriba y por abajo, al tamaño que dicta el zoom. Las demás muestran un rectángulo del tamaño de la página hasta que llegan.
  - **Zoom:** el mismo que en imágenes, con «Fit width» por defecto.
  - **Navegación:** `PageUp`/`PageDown`, `Home`/`End` y un campo «página N de M» en la barra del visor (escribir un número y `Enter` salta a esa página).
  - **Miniaturas:** columna lateral de miniaturas, plegable y a la izquierda, rasterizadas a baja resolución solo mientras está abierta. Un clic salta a la página.
  - **Texto:**
    - Se extrae por página con sus posiciones, en el worker y de forma perezosa (la primera vez que se selecciona o se busca).
    - Arrastrar selecciona texto, y `Ctrl+C` o el menú contextual («Copy») lo copia.
    - `Ctrl+F` abre la barra de búsqueda del editor (SPEC 18): resalta las coincidencias en las páginas, `Enter`/`Shift+Enter` saltan entre ellas y se muestra «N de M».
    - Si un PDF no tiene capa de texto (escaneado), la barra lo indica.
  - **PDF protegido con contraseña:** muestra sus detalles y «Protected PDF», sin pedir la contraseña.

- **Panel de detalles** (`src/ui/viewer/details.rs`):
  - Panel plegable a la derecha del visor, cerrado por defecto y con un botón ⓘ en la barra del visor. Una vez abierto, los siguientes archivos lo muestran hasta que se cierra; en memoria, no se guarda.
  - Bajo cada imagen la barra muestra dimensiones, peso y zoom.
  - Una lista de etiqueta y valor que se puede seleccionar y copiar, y un botón para copiar cada valor.
  - **Comunes:** nombre, ruta relativa, tamaño en disco (legible y en bytes), fecha de modificación y de creación (si el SO la da), y formato con su tipo MIME.
  - **Imágenes:**
    - Dimensiones en px, megapíxeles y relación de aspecto.
    - Tipo de color, profundidad de bits y si tiene canal alfa.
    - Fotogramas y duración total (animadas).
    - Tamaños contenidos (ICO).
    - Perfil de color embebido, si existe.
  - **EXIF (JPEG, y WebP/AVIF/PNG si lo traen)** con `kamadak-exif` (Rust puro):
    - Cámara (marca y modelo) y objetivo.
    - Fecha de captura.
    - Exposición, apertura, ISO y distancia focal.
    - Orientación.
    - GPS en grados decimales, con un botón «Open in map» que abre `https://www.openstreetmap.org/?mlat=…&mlon=…` en el navegador del sistema solo al pulsarlo.
  - **SVG:** `viewBox`, `width`/`height` declarados y número de elementos.
  - **PDF:**
    - Número de páginas y tamaño de la página actual (mm y pulgadas).
    - Versión de PDF.
    - Título, autor, asunto, palabras clave, creador y productor.
    - Fechas de creación y modificación.
    - Si está cifrado y si tiene capa de texto.
  - Los metadatos se leen en el worker. El panel muestra «…» en los valores que aún no han llegado.

- **Integración:**
  - Hacer clic en Files, abrir desde la paleta, abrir enlaces de la terminal a estos archivos y «Open file» abren el visor.
  - El menú contextual del visor incluye «Copy image» (copia el RGBA al portapapeles con `arboard`; en PDF, la página bajo el puntero), «Copy path», «Reveal in file manager» y «Open with system viewer».
  - Si el archivo cambia en disco (watcher de SPEC 13), el visor recarga solo.
  - En el visor no se aplican «Changed on disk» ni el estado modificado, salvo en la vista de código del SVG.
  - Las acciones nuevas van en `src/bindings.rs`: `viewer_toggle_preview` (`Ctrl+Shift+V` / `Cmd+Shift+V`, solo con una ventana de archivo enfocada, sin tocar el pegado de la terminal), `viewer_zoom_fit` (`Ctrl+0`), `viewer_zoom_actual` (`Ctrl+1`) y `viewer_toggle_details` (`Ctrl+Shift+I`).
  - Documentación: `docs/editor.md` (sección nueva «Images and PDF»), `docs/shortcuts.md`, `README.md`, `docs/ROADMAP.md`, `CHANGELOG.md` y `THIRD_PARTY_LICENSES` (regenerado con `scripts/gen_third_party_licenses.py`).

**Fuera de alcance (para specs futuras):**

- Vista previa de Markdown → SPEC 24.
- Editar imágenes (recortar, rotar, redimensionar o convertir formatos).
- Anotar, rellenar formularios o firmar PDF, y pedir la contraseña de un PDF protegido.
- Vídeo y audio.
- HEIC/HEIF, TIFF, RAW de cámara, PSD y formatos 3D.
- Comparar imágenes en el diff de git (el diff de un binario sigue como hoy).
- Arrastrar imágenes del visor a otras apps.

## Modelo de datos

### Tipos de medio (`src/media/mod.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Raster(RasterFormat), // Png, Jpeg, Gif, WebP, Bmp, Ico, Avif
    Svg,
    Pdf,
}

/// Opaque texture handle owned by the renderer (SPEC 23).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageId(pub u64);

/// A decoded frame, ready for `write_texture` (RGBA8, premultiplied).
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
}

pub struct Animation {
    pub frames: Vec<DecodedImage>,
    pub delays: Vec<Duration>, // same length as frames
}
```

### Detalles (`src/media/details.rs`)

```rust
pub struct MediaDetails {
    pub file: FileDetails,              // name, relative path, size, modified, created, mime
    pub image: Option<ImageDetails>,    // width, height, color type, bit depth, alpha, frames, duration, icc, ico sizes
    pub exif: Option<ExifDetails>,      // make, model, lens, taken, exposure, f-number, iso, focal, orientation, gps
    pub svg: Option<SvgDetails>,        // view_box, width, height, elements
    pub pdf: Option<PdfDetails>,        // pages, version, title, author, subject, keywords, creator, producer, dates, encrypted, has_text
}
```

### Peticiones y eventos (`src/media/worker.rs`, `src/event.rs`)

```rust
pub enum MediaRequest {
    Open { doc: DocId, path: PathBuf, kind: MediaKind },
    RasterizeSvg { doc: DocId, request: u64, source: Arc<str>, scale: f32 },
    RenderPdfPage { doc: DocId, request: u64, page: u32, scale: f32, thumbnail: bool },
    ExtractPdfText { doc: DocId, page: u32 },
    Close { doc: DocId },
}
```

Variantes nuevas de `UserEvent`:

- `MediaOpened { doc, details: Box<MediaDetails>, content: MediaContent }`, donde `MediaContent` es `Still(DecodedImage)`, `Animated(Animation)`, `Svg` o `Pdf { page_sizes: Arc<[(f32, f32)]> }`.
- `SvgRasterized { doc, request, image: DecodedImage }`.
- `PdfPageRendered { doc, request, page, thumbnail, image: DecodedImage }`.
- `PdfTextReady { doc, page, runs: Arc<[TextRun]> }`, donde `TextRun` es el texto con su rectángulo en coordenadas de página.
- `MediaFailed { doc, error: String }`.

### Estado por pestaña (`src/ui/viewer/mod.rs`)

```rust
pub enum ViewContent {
    Code,                 // SPEC 13/18 (unchanged)
    Media(MediaView),     // raster, SVG or PDF
}

pub struct MediaView {
    pub kind: MediaKind,
    pub zoom: Zoom,                 // Fit | FitWidth | Factor(f32)
    pub pan: [f32; 2],
    pub show_source: bool,          // SVG: Ctrl+Shift+V
    pub playing: bool,              // animations
    pub page: u32,                  // PDF: current page (0-based)
    pub thumbnails_open: bool,
    pub textures: Vec<(u32, ImageId)>, // frame or page -> texture; freed when hidden
    pub details: Option<Box<MediaDetails>>,
}
```

Convenciones: el zoom, la vista, la página y los paneles viven en memoria y no se guardan en `session.json`. Las pestañas multimedia sí se restauran como pestañas abiertas, igual que las de código (SPEC 18).

## Plan de implementación

1. **Prueba técnica de dependencias.** Verificar en Windows, Linux y macOS con MSRV 1.92: `image` (con PNG, JPEG, GIF, WebP, BMP e ICO, y `avif-native`), `dav1d` estático, `resvg`/`usvg`, `kamadak-exif` y la crate de PDF en Rust puro (candidata `hayro`), incluida su extracción de texto con posiciones. Anotar en esta spec las versiones elegidas y el aumento del binario de release. Si la crate de PDF no extrae texto con posiciones, registrar la desviación (selección y búsqueda pasan al ROADMAP) antes de seguir.
2. **Primitiva de imágenes.** Crear `src/renderer/image.rs` (pipeline, shader, `ImageId`, subida y liberación, presupuesto de VRAM) y una función de pintado en `src/ui/primitives.rs`. Añadir tests de la contabilidad del presupuesto y una prueba visual con `--bench files`.
3. **Detección de tipos y `media-worker`.** Crear `src/media/{mod,worker}.rs`, con la detección por *magic bytes* y el worker perezoso con cancelación, y las variantes de `UserEvent`. Tests de la detección con muestras de cada formato en `tests/fixtures/media/`.
4. **Imágenes ráster estáticas.** Decodificar en el worker (con reducción si excede el límite de textura y orientación EXIF), crear `ViewContent::Media` y abrir el visor desde Files en vez de `OpenError::Binary`. Añadir zoom, arrastre, fondo de cuadros y los estados «Decoding…», error y «>200 MP».
5. **Animaciones GIF/WebP.** Decodificar los fotogramas con su límite de memoria, con un temporizador que solo corre visible y no minimizado, y el botón de pausa. Test de que el temporizador se para al ocultar la pestaña.
6. **AVIF.** Añadir la feature `avif` (activa por defecto) con `dav1d` estático, ajustar `.github/workflows/ci.yml` y `release.yml` para los tres SO y el respaldo de solo cabecera cuando la feature está apagada.
7. **SVG.** Rasterizar con `resvg` según el zoom (con debounce) y la alternancia imagen/código con `viewer_toggle_preview` y el botón, rasterizando el buffer sin guardar.
8. **Panel de detalles e EXIF.** Crear `src/media/details.rs` y `src/ui/viewer/details.rs` (comunes, imagen, EXIF con GPS y «Open in map», SVG), plegable con `Ctrl+Shift+I` y copiable. Tests de la lectura de metadatos con las muestras.
9. **PDF: render y navegación.** Crear `src/media/pdf.rs` y `src/ui/viewer/pdf.rs` (scroll continuo, render de páginas visibles ±1, «Fit width», `PageUp`/`PageDown`, campo de página), los metadatos del PDF en el panel de detalles y el estado «Protected PDF».
10. **PDF: miniaturas.** Añadir la columna plegable con miniaturas de baja resolución rasterizadas solo mientras está abierta.
11. **PDF: selección, copia y búsqueda.** Extraer el texto con posiciones de forma perezosa, con selección por arrastre, `Ctrl+C`, «Copy» en el menú y `Ctrl+F` con resaltado y «N de M». Tests de la búsqueda sobre `TextRun` de prueba.
12. **Menú contextual, recarga y restauración.** Añadir «Copy image», «Copy path», «Reveal» y «Open with system viewer», la recarga por el watcher y la restauración de las pestañas multimedia al reabrir la sesión.
13. **Documentación y cierre de release `v1.3.0`.** Actualizar `docs/editor.md`, `docs/shortcuts.md`, `README.md`, `docs/ROADMAP.md` (quitar «Vista de imágenes» de «Después de 1.0»), `CHANGELOG.md` y las licencias de terceros. Subir `Cargo.toml` a `1.3.0`, verificar los criterios y marcar la spec como `Implementado`.

### Resultado del paso 1 (2026-12-13)

**Desviación aprobada:** el MSRV sube de 1.85 a **1.92**. Ninguna versión de `hayro` compila con 1.85, y el propio xlr8 ya no lo hacía (`ignore` 0.4.30). La subida activó 56 avisos de clippy en código existente, corregidos de forma mecánica.

| Crate | Versión | Comprobado |
| --- | --- | --- |
| `image` (PNG, JPEG, GIF, WebP, BMP, ICO) | 0.25 | Compila |
| `resvg` / `usvg` | 0.50 | Compila |
| `kamadak-exif` | 0.6 | Compila (BSD-2-Clause) |
| `hayro` (con `hayro-cmap`, `kurbo`) | 0.10 | Renderiza y extrae texto con posiciones |

- **Binario de release (Windows):** de 16,8 MB a 24,8 MB (+8,0 MB), sin AVIF.
- **Pendiente:** `avif-native` y `dav1d` estático se verifican en el paso 6 (requieren meson, ninja y nasm). Linux y macOS se verifican en CI.

### Cierre (2026-12-14)

**Desviaciones aprobadas o decididas al implementar:**

- Sale en **v1.2.0**, junto con SPEC 22 y 24, no en v1.3.0 (decisión del usuario).
- MSRV 1.92 (ver paso 1).
- `panic = "unwind"` en release: un pánico en `media-worker` solo falla ese archivo; en cualquier otro hilo el proceso aborta como antes.
- El paso 6 (AVIF) se hizo después del 12. `dav1d` se compila desde fuente (`.cargo/config.toml`).
- Las acciones `viewer_*` no tienen atajo en el keymap global (`Ctrl+0`, `Ctrl+1` y `Ctrl+Shift+V` ya tenían otro uso): la ventana de archivo resuelve sus teclas.
- Las texturas de pestañas ocultas se conservan hasta llegar a los 256 MB, en vez de liberarse al ocultarse.
- `TextRun` es un glifo (o el blanco entre palabras), no un tramo de línea.
- Un detalle se copia con su botón o pulsando la fila y `Ctrl+C`; no hay selección de texto por arrastre en el panel.
- Las miniaturas empiezan cerradas.
- «Tiene capa de texto» no se muestra en los detalles: se sabe al buscar, con «No text in this PDF».
- El binario de Windows pasa de 16,8 MB a 33,6 MB.

**Medido** (Windows, RTX 4050, frente a v1.2.0 sin SPEC 23, medianas):

| Métrica | Antes | Ahora |
| --- | --- | --- |
| Primer frame (`--bench perf`) | 1350 ms | 1331 ms |
| RAM en reposo, 1 pestaña | 250,6 MB | 251,5 MB |
| RAM en reposo, 10 pestañas | 254,9 MB | 255,8 MB |
| Hilos en reposo | 31 | 31 |
| Tecla a `present`, editor (media / p99) | 5,52 / 7,6 ms | 5,54 / 7,7 ms |
| Volcado de 100 MB | 137 s | 137 s |

**Comprobado en la app (2026-12-14, Windows)** con una copia desechable que abre archivos de muestra y llama a los mismos métodos que el ratón y los botones, con datos y ajustes aislados y capturas de la ventana: 9 formatos como pestaña; foto vertical derecha; ajuste, `Ctrl+rueda` y arrastre; GIF cada 149 ms (el archivo dice 150), sin temporizador en pestaña oculta ni minimizado y reanudado al restaurar; SVG a 400 %, código y edición sin guardar; detalles de imagen, EXIF y PDF; navegación, miniaturas, búsqueda y selección en PDF; escaneado, protegido y corruptos; PDF de 300 páginas en 29 ms con 3 páginas en memoria; 10 imágenes de 12 MP con pico de 240 MB y 0 al cerrar (medido con `Renderer::image_bytes`, no desde `--bench perf`).

**Pendiente:**

- Atajos de teclado sin pulsar de verdad (`Ctrl+0`, `Ctrl+1`, `Ctrl+Shift+I`, `PageUp`/`PageDown`, `Home`/`End`, `Ctrl+C`, `Ctrl+F`) y el arrastre de selección con el ratón: su lógica está comprobada.
- Latencia con una imagen de 50 MP: se muestra en 0,4 s, pero la subida de la textura detiene una vez el bucle de eventos 52–60 ms (en reposo, máximo 6 ms).
- Linux y macOS: CI no ha corrido con estos cambios.

### Ajustes tras la primera prueba del usuario (2026-12-14)

Pedidos por el usuario y aplicados sobre la spec ya implementada:

- El panel de detalles sale cerrado; al abrirlo queda abierto para los siguientes archivos hasta cerrarlo (antes: abierto, por ventana).
- La barra bajo la imagen añade el peso: dimensiones · peso · zoom.
- «Ajustar» llena el visor en vez de parar en el 100 %: un icono de 24×24 se ve ampliado al abrirlo.
- Corregido un fallo ajeno al visor, visto en **Settings › Themes**: al desplazar, las vistas previas de las tarjetas fuera de la lista se pintaban sobre la cabecera. Un recorte vacío contaba como «sin recorte» (`Rect::clip_array`), así que se corrige para toda la interfaz.

## Criterios de aceptación

- [x] Pulsar en Files un PNG, JPG, GIF, WebP, BMP, ICO, AVIF, SVG o PDF lo abre en la misma ventana de archivo como una pestaña, sin «Binary file».
- [x] Una foto JPG vertical con orientación EXIF se ve derecha.
- [ ] Una imagen se abre llenando el visor, también las pequeñas. `Ctrl+rueda` hace zoom alrededor del puntero, `Ctrl+0` ajusta, `Ctrl+1` pone el 100 % y arrastrar la desplaza.
- [x] Un PNG con transparencia muestra el fondo de cuadros.
- [x] Un GIF o WebP animado se reproduce a su velocidad, y el botón lo pausa y lo reanuda. Con la pestaña oculta o la ventana minimizada, no se programan frames (la CPU baja a 0 %).
- [x] Un SVG abre como imagen nítida a cualquier zoom. `Ctrl+Shift+V` o el botón muestran su código editable con resaltado. Volver a la imagen tras editar muestra el cambio sin guardar.
- [x] `Ctrl+Shift+V` en una terminal sigue pegando.
- [ ] El panel de detalles muestra nombre, ruta, peso, fechas, formato, dimensiones, megapíxeles, tipo de color, profundidad y alfa. En fotos con EXIF también muestra cámara, objetivo, fecha de captura, exposición, ISO, focal y GPS. `Ctrl+Shift+I` lo pliega y lo despliega.
- [x] «Open in map» solo abre el navegador al pulsarlo. Ninguna otra parte del visor usa la red.
- [x] Un PDF de 300 páginas abre en menos de 500 ms hasta mostrar la primera página en la máquina de referencia, y solo se rasterizan las páginas visibles ±1.
- [x] El panel de detalles del PDF muestra páginas, tamaño, versión, título, autor, productor y fechas.
- [ ] `PageUp`/`PageDown`, `Home`/`End`, el campo de página y las miniaturas llevan a la página correcta.
- [ ] En un PDF con texto, arrastrar selecciona texto, `Ctrl+C` lo copia y `Ctrl+F` resalta las coincidencias con «N de M».
- [x] En un PDF escaneado, la barra de búsqueda indica que no hay texto.
- [x] Un PDF protegido muestra sus detalles y «Protected PDF» sin cerrar xlr8.
- [x] Un archivo corrupto muestra el error y «Open with system viewer» sin cerrar xlr8.
- [ ] Ninguna decodificación, rasterización ni extracción ocurre en el hilo de UI. Abrir una imagen de 50 MP no sube la latencia de tecla a `present` de otra terminal por encima del valor de v1.2.0 en `--bench perf`.
- [x] Con 10 imágenes grandes abiertas en pestañas, la VRAM de imágenes no pasa de 256 MB (contador de `--bench perf`). Cerrar sus pestañas la libera.
- [x] Sin abrir ningún archivo multimedia, el hilo `media-worker` no existe, y el arranque y la RAM en reposo no cambian frente a v1.2.0 (diferencia ≤ 5 %).
- [ ] `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo build --release` pasan en Windows, Linux y macOS, con AVIF incluido.

## Decisiones

- **Sí:** ver imágenes y PDF en la misma ventana de archivo, como una pestaña más. Lo pidió el usuario y reutiliza pestañas, restauración y watcher.
- **Sí:** el crate `image` en Rust puro para PNG, JPG, GIF, WebP, BMP e ICO. Cubre los formatos comunes sin dependencias C.
- **Sí:** AVIF con `dav1d` enlazado estáticamente. Lo eligió el usuario por velocidad. Es la única dependencia C nueva, va tras una feature `avif` activa por defecto y tiene un respaldo de solo detalles.
- **Sí:** SVG con `resvg`, rasterizado al zoom mostrado. Se ve nítido sin guardar una imagen enorme en VRAM.
- **Sí:** `Ctrl+Shift+V` alterna imagen y código en SVG, y en SPEC 24 alterna Markdown y vista previa. Un único atajo para «ver como resultado / ver como código», solo activo en ventanas de archivo, para no romper el pegado de la terminal.
- **Sí:** PDF con render en Rust puro, eligiendo la crate en una prueba técnica. Mantiene xlr8 como un único binario sin DLL extra. La alternativa, PDFium, se descartó por el coste de distribuirlo.
- **No:** PDFium. Habría que distribuir `libpdfium` por SO (~5-7 MB) y gestionar su carga dinámica.
- **Sí:** solo rasterizar las páginas visibles ±1 y las miniaturas solo con su columna abierta. El coste de un PDF largo no depende de su número de páginas.
- **Sí:** presupuesto de 256 MB de VRAM para imágenes, liberando las pestañas ocultas. Evita que muchas fotos abiertas disparen el consumo (SPEC 20).
- **Sí:** EXIF con `kamadak-exif` (Rust puro) y GPS con un mapa que solo se abre al pulsar. Da la información sin hacer peticiones de red automáticas.
- **Sí:** panel de detalles lateral y plegable. Lo eligió el usuario; deja toda la información visible sin tapar la imagen.
- **No:** editar imágenes, ni anotar o rellenar PDF. Excede el objetivo de un visor rápido.
- **No:** pedir la contraseña de un PDF protegido. Caso raro que añade UI de credenciales; se reconsidera si se pide.

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| La crate de PDF en Rust puro no compila con MSRV 1.92 o no extrae texto con posiciones | El paso 1 lo verifica antes de cualquier otro código. Las alternativas se anotan y, si ninguna cumple, selección y búsqueda pasan al ROADMAP como desviación aprobada. |
| Algunos PDF se ven peor que en un visor nativo (fuentes raras, transparencias) | «Open with system viewer» siempre está a mano. Los fallos de render de una página no cierran el visor. |
| `dav1d` complica el build en Windows y macOS (meson, nasm) | Se compila estático en CI en el paso 6 y se documenta en `README.md`. La feature `avif` permite compilar sin AVIF si un entorno no puede. |
| Las imágenes enormes llenan RAM o VRAM | Límite de 200 MP, reducción al límite de textura, límite de 256 MB por animación y presupuesto global de VRAM. |
| `Ctrl+Shift+V` choca con el pegado de la terminal | La acción solo se resuelve con una ventana de archivo enfocada. Hay un test de bindings que lo cubre. |
| El aumento del binario (image, resvg, dav1d, PDF) | Se mide en el paso 1 y se anota en esta spec y en `docs/PERFORMANCE.md`. Solo se compilan los decodificadores de los formatos listados. |

## Qué **no** entra en esta spec

- Vista previa de Markdown (SPEC 24).
- Edición de imágenes, anotación y formularios PDF, y contraseña de PDF.
- Vídeo, audio, HEIC, TIFF, RAW y PSD.
- Diff visual de imágenes en git.

Cada uno de esos puntos, si entra, irá en su propia spec.
