# SPEC 14 — Sesiones persistentes, cierre seguro, navegador integrado y notificaciones

> **Estado:** Implementado
> **Depende de:** SPEC 08, SPEC 09, SPEC 13 (Files/Changes)
> **Fecha:** 2026-12-05 · **Reestructurada:** 2026-12-06
> **Objetivo:** Que cerrar xlr8 cancele con ^C lo que esté corriendo y que al reabrirlo vuelvan las pestañas con su cwd y su salida; un navegador **dentro de xlr8** (panel acoplado a la derecha de la terminal o flotante) para ver los servidores de localhost detectados o cualquier URL, con ayudas de desarrollo; Files y Changes separables en un panel flotante; y notificaciones de escritorio de los eventos importantes.

## Por qué existe esta spec

xlr8 se usa para trabajar con agentes de IA (Claude Code, Codex CLI) y servidores de desarrollo que corren durante horas.
Hoy cerrar la ventana mata cada shell al instante (`TermSession::kill` en `WindowEvent::CloseRequested`) y se pierde todo: pestañas, cwd y salida.
SPEC 08 dejó los bloques como vistas sin copia sobre la grid; SPEC 09 dejó `JsonWriter` (escritura atómica con debounce fuera del hilo de UI).
SPEC 12 dejó `state.json` para el estado local; SPEC 13 delegó aquí qué estado de UI persiste.
SPEC 07 reservó `open_browser` (`Ctrl+Shift+B` / `Cmd+Shift+B`) y la barra superior tiene el botón «Browser — coming soon».

Decisiones cerradas por el usuario: sin MCP ni skills y no se restaura el estado interno de los procesos (los shells se relanzan). La decisión original «sin navegador embebido, solo el navegador del sistema» se **revocó** el 2026-12-06 (ver «Reestructuración»).

## Reestructuración (2026-12-06)

Con las partes de sesión, cierre, detección de puertos y notificaciones ya implementadas, el usuario pidió cambiar la vista previa: «la idea del navegador es que tuviese una interfaz de navegador el mismo programa de XLR8, no colocar un puerto y que abra el navegador; que se abra del lado derecho y se pueda ver dentro del programa», separable de la terminal y flotante, con la misma posibilidad para Files y Changes, navegación libre, escribir solo el puerto para abrir localhost y funciones útiles para desarrollo.

Lo que cambia respecto al plan original:

- El botón Browser y `open_browser` muestran/ocultan un **panel de navegador propio** (vista web nativa del SO vía `wry`) en vez de abrir el navegador del sistema. El navegador del sistema queda como alternativa (`browser.embedded: false`, sin motor web disponible, Wayland, o compilado sin la feature `browser`), con el menú de la v0.15 original.
- El panel se acopla a la derecha de la terminal (la terminal se estrecha) o **flota** sobre ella; Files/Changes también pueden flotar (**paneles flotantes**).
- Ayudas de desarrollo: barra de servidores locales, recarga al reiniciar el servidor, contador de errores de consola, DevTools, viewports móvil/tablet, zoom, `Ctrl+clic` en URLs locales de la terminal, comandos de paleta.
- La detección de puertos (pasos 13–14) se mantiene igual: alimenta el panel.
- Se añaden los pasos 20–26 al plan y sus criterios; lo ya hecho no cambia.

Se mantiene como una sola spec (v0.15.0 del plan): las cuatro partes comparten el escáner del hilo lector, el cierre de la app y la página de ajustes nueva. El plan va por fases commiteables.

Prioridad de xlr8: el hilo de UI no serializa, no escribe en disco, no comprueba puertos ni lanza notificaciones. El throughput no cae por el escáner de puertos ni por los snapshots.

## Alcance

**Dentro:**

- **Persistencia de sesión** (`src/restore/`):
  - `data_dir/session.json`: metadatos (ventana, layout, pestañas, bloques, estado de UI). Versionado con `version: 1`.
  - `data_dir/session/<tab_key>.ansi`: la salida de cada pestaña, un archivo por pestaña. `tab_key` es un identificador aleatorio de 16 hex que nace con la pestaña y se conserva entre restauraciones.
  - Se guarda: posición, tamaño, monitor (nombre), maximizado y pantalla completa de la ventana; `layout.mode`, visibilidad, ancho y sección del lateral; carpetas expandidas del árbol de archivos (por raíz); orden de las pestañas y la activa; por pestaña: id del perfil, título personalizado, título OSC, cwd, la vista abierta (archivo o diff, con ruta, modo y línea superior) y sus bloques.
  - Por bloque: los campos de `CommandRecord` (comando, cwd, inicio, fin, duración, código de salida, estado) y su rango de líneas relativo al inicio del `.ansi`.
  - La salida: las últimas `session.max_lines_per_tab` líneas (5 000 por defecto) de la pantalla principal (scrollback + pantalla visible), como líneas lógicas (las líneas partidas por ajuste se unen) con secuencias SGR para colores y atributos (negrita, cursiva, subrayado, inverso, tachado, atenuado) y OSC 8 para los hipervínculos. La pantalla alternativa no se guarda.
  - Cuándo: 2 s después del último cambio y nunca más de `session.max_save_delay_secs` (10 s) bajo salida continua; además al cerrar. Un cambio es: salida nueva, pestaña abierta/cerrada/movida, cwd, título, bloque nuevo o terminado, vista abierta/cerrada, lateral, carpetas expandidas, ventana movida o redimensionada.
  - Snapshot incremental por pestaña: solo se reserializan las pestañas con cambios. Las líneas que ya están en el scrollback no cambian salvo con un resize (reflow); se guardan en una caché por línea absoluta (`AbsLine`) y solo se convierten a ANSI las nuevas. Un resize invalida la caché de esa pestaña.
  - El hilo `session-store` hace el snapshot: bloquea el `Term` de la pestaña (`FairMutex`) por trozos de 1 000 líneas, copia celdas y suelta el lock; convierte a ANSI fuera del lock. El hilo de UI solo envía los metadatos (estructuras pequeñas) y las marcas de cambio.
  - Escritura atómica con `JsonWriter` (SPEC 09) para `session.json` y la misma escritura atómica (`write_atomic`) para cada `.ansi`. Al guardar se borran los `.ansi` de pestañas que ya no existen.
  - `session.json` lleva `clean_shutdown`: `false` mientras xlr8 corre, `true` solo en el guardado final de un cierre ordenado.
  - Con `session.max_lines_per_tab: 0` no se guarda salida (solo pestañas, cwd y bloques sin texto).
- **Una sola instancia dueña:** lock exclusivo `data_dir/session.lock` al arrancar (Windows: `OpenOptions` con `share_mode(0)`; Unix: `libc::flock(LOCK_EX | LOCK_NB)`). La instancia que lo obtiene restaura y guarda. Las demás arrancan limpias, no leen ni escriben la sesión y lo registran en el log. El lock se suelta al salir (también si el proceso muere: lo libera el SO).
- **Restaurar al abrir** (`session.restore: true` por defecto):
  - Se lee `session.json` en el arranque (pequeño). Cada pestaña se crea con su perfil y se lanza el shell en su cwd. Si el cwd ya no existe, se usa el directorio del perfil y el bloque separador lo indica. Si el perfil ya no existe, se usa el perfil por defecto y un toast `Warning` lo dice.
  - La salida guardada se reinyecta en el `Term` nuevo: el hilo lector de la sesión lee el `.ansi` y lo alimenta al procesador VT **antes** de su primera lectura del PTY (mismo hilo, orden garantizado; el hilo de UI no toca el archivo). Las líneas se reajustan al ancho actual de forma natural.
  - Tras la salida restaurada se escriben los saltos de línea necesarios para que toda ella quede en el scrollback y la pantalla visible empiece vacía. Así el repintado inicial de ConPTY o un `clear` del shell no la borra.
  - Separador entre lo restaurado y lo nuevo: una banda de ancho completo con el texto «Session restored · <fecha y hora del guardado>» (y «· folder not found, started in <dir>» si aplica). Se pinta como el banner de bloque de SPEC 08 (`BLOCK_BANNER_H`).
  - Los bloques restaurados son históricos: se pintan con la salida atenuada (alfa `RESTORED_ALPHA = 0.6` sobre el color de la celda), su cabecera muestra la hora original y no se pueden re-seleccionar como «bloque en curso». Búsqueda, selección, copiar y scroll funcionan como en cualquier bloque.
  - Un bloque que estaba `Running` al guardar se restaura como `Interrupted` con la etiqueta:
    - «^C · interrupted when xlr8 closed» si `clean_shutdown` era `true`;
    - «interrupted · xlr8 did not close cleanly» si era `false` (crash o apagado).
  - Los bloques interrumpidos restaurados tienen el botón «Rerun» en su cabecera: copia el comando al editor de entrada de esa pestaña sin ejecutarlo y le da el foco.
  - Los registros restaurados no se envían otra vez al historial ni a las estadísticas de SPEC 09.
  - La vista de archivo o diff guardada se reabre; si el archivo ya no existe, la pestaña queda en la terminal (aviso en el log, sin toast).
  - Ventana: si el monitor guardado existe y la posición cae dentro de él, se usan posición y tamaño; si no, tamaño guardado (limitado al monitor principal) centrado en el principal. Maximizado y pantalla completa se reaplican.
  - Si xlr8 se abre con `--profile` (u otro argumento que pide una pestaña), se restaura la sesión y además se abre esa pestaña como activa.
  - `session.json` inválido: se renombra a `session.corrupt.json` (sustituye al anterior), se arranca limpio y un toast `Warning` lo indica. Versión mayor que la conocida: se arranca limpio sin tocar el archivo y se registra en el log. Un `.ansi` ausente o ilegible: la pestaña se restaura sin salida.
  - Con `session.restore: false` se arranca limpio, pero se sigue guardando (activarlo después restaura la última sesión).
- **Acción «Clear Saved Session»** (paleta y botón en ajustes): borra `session.json`, `session.corrupt.json` y la carpeta `session/` en el hilo `session-store`. La sesión actual se vuelve a guardar en el siguiente cambio; por eso la página de ajustes lo explica en el texto del botón («Forget the saved tabs and output. The current tabs are saved again on the next change.»).
- **Cierre seguro** (`src/shutdown.rs`):
  - «Ocupada» = pestaña con un `CommandRecord` en `Running` (`C` sin `D`) o con `InputMode::DirectTui`. Una pestaña sin integración de shell (`InputMode::Classic`) se trata como ocupada si su shell tiene procesos hijos en primer plano: en Unix, `process_group_leader()` del PTY distinto del pid del shell; en Windows siempre se le manda la secuencia (un ^C a un shell en reposo solo pinta un prompt nuevo).
  - Secuencia por pestaña ocupada, todas en paralelo y sin bloquear el hilo de UI:
    1. Escribir `\x03` al PTY (ConPTY lo convierte en `CTRL_C_EVENT`; en Unix la disciplina de línea manda `SIGINT` al grupo en primer plano). En Unix también `libc::killpg(process_group_leader, SIGINT)` por si la TUI tiene `ISIG` desactivado.
    2. Si a los 300 ms sigue ocupada, segundo `\x03` (y `killpg` en Unix). Claude Code necesita el segundo para salir.
    3. Si a `session.close_timeout_ms` (1 500 por defecto) sigue ocupada, se mata: `ChildKiller::kill` del shell y se cierra el PTY (`ClosePseudoConsole` en Windows; cerrar el maestro en Unix manda `SIGHUP` a la sesión).
  - La pestaña deja de estar ocupada cuando llega `OSC 133;D`, sale de la pantalla alternativa a un prompt (`OSC 133;A`) o el shell termina.
  - Cierre de la ventana: con alguna pestaña ocupada, la ventana sigue visible con una franja sobre la barra de estado «Stopping N processes…» y los botones se desactivan. Un segundo clic en cerrar (o `Alt+F4` / `Cmd+Q` otra vez) mata al instante. Cuando todas terminan (o vencen), se marca `clean_shutdown: true`, se hace el guardado final (snapshot de todas las pestañas) y se sale. El hilo de UI espera el evento `SessionSaved` con un tope de 1 s; si no llega, sale igual (el guardado periódico anterior sigue en disco).
  - Los bloques cancelados quedan `Interrupted` (código 130 o el que dé el shell) y se guardan con su salida, incluido el `^C` que imprima el proceso. Los que hubo que matar se guardan como `Running` y se restauran con la etiqueta de interrupción al cerrar (el guardado final usa `clean_shutdown: true`).
  - Cerrar **una pestaña** con algo corriendo usa la misma secuencia en segundo plano: la pestaña desaparece de la UI al instante y su sesión se cancela y se mata sin que nadie espere. Su `.ansi` se borra en el siguiente guardado.
  - `session.confirm_close`: `"never"` (por defecto), `"running"` (diálogo solo si hay pestañas ocupadas) o `"always"`. El diálogo es el modal de SPEC 12: «Close xlr8? N processes are running and will be stopped with Ctrl+C.», botones «Close» (primario) y «Cancel», casilla «Don't ask again» que pone `"never"`. Cerrar una pestaña ocupada pregunta solo con `"running"` o `"always"`.
  - Cerrar el último shell (`exit`) sigue cerrando la app como hoy, guardando antes.
- **Detección de servidores locales** (`src/ports.rs`, sin cambios en la reestructuración):
  - Detección en el hilo lector de cada sesión, sobre la salida nueva: un filtro propio quita las secuencias de escape (CSI, OSC, DCS, ESC sueltos) y acumula texto plano por línea (tope 4 KB por línea; lo que pase se descarta hasta el siguiente `\n`). Así se detecta `http://localhost:\x1b[1m5173\x1b[22m/` (formato de Vite).
  - En cada línea completa: `memchr::memmem` busca `localhost`, `127.0.0.1`, `0.0.0.0`, `[::1]` y `[::]`. Solo con un acierto se analiza: `(http|https)://` opcional, host, `:` y puerto 1–65535, y una ruta opcional hasta el primer espacio. Sin esquema se usa `http`. Puertos sin host (`port 3000`) no cuentan.
  - URL a abrir: la detectada, con `0.0.0.0`, `[::]` cambiados por `localhost` y sin puntuación final (la misma regla que `links.rs`).
  - Comprobación en el hilo `port-probe`: `TcpStream::connect_timeout` de 300 ms a `127.0.0.1:<puerto>` y, si falla y el host era `localhost` o IPv6, a `[::1]:<puerto>`. Si no escucha, 3 reintentos cada 500 ms; luego se descarta. Se re-comprueba al abrir el panel o el menú y al llegar `OSC 133;D` en esa pestaña; un puerto que ya no escucha se quita.
  - Por pestaña, como mucho 16 URLs vivas (la más antigua sale). Mismo puerto detectado de nuevo: se actualiza la URL y pasa a la más reciente. No se persisten.
  - Insignia en el botón Browser con el número de puertos vivos de la pestaña activa. `browser.detect_ports: false` apaga el escáner.
- **Navegador integrado** (`src/browser/`, `src/ui/browser_panel.rs`, `src/app/browser_ui.rs`):
  - Vista web nativa hija de la ventana de xlr8 con `wry` 0.57 (WebView2 en Windows, WKWebView en macOS, WebKitGTK en Linux bajo X11), colocada sobre el rectángulo de la página que dibuja el panel. Se crea la primera vez que el panel muestra una página (sin coste si nunca se abre). Datos del navegador (cookies, almacenamiento, caché) en `data_dir/webview/`.
  - **Panel acoplado** a la derecha, bajo la barra superior y sobre la barra de estado: la terminal, el editor de entrada y los bloques se estrechan (`ViewportInsets.right`); ancho por defecto 520 lógicos, redimensionable arrastrando su borde izquierdo, siempre dejando 320 lógicos a la terminal. Los toasts se colocan fuera de la página.
  - **Panel flotante** (botón de la barra o `Browser: Float / Dock`): marco con cabecera (título de la página, botones acoplar y cerrar), se mueve por la cabecera y se redimensiona por bordes y esquinas (mínimo 280 × 220), siempre dentro de la ventana.
  - **Barra de herramientas** dibujada por xlr8: atrás, adelante, recargar/detener, campo de dirección, viewport, insignia de consola, DevTools, abrir en el navegador del sistema, flotar/acoplar, cerrar (acoplado). Línea `accent` bajo la barra mientras carga.
  - **Campo de dirección** (`resolve_input`): un puerto (`3000`, `:5173`, `8080/api`) abre `http://localhost:<puerto>`; un host local (`127.0.0.1:8000`, `[::1]:3000`, `0.0.0.0:8080` → `localhost`) con `http://`; una URL con esquema (`http`, `https`, `file`, `about`) tal cual; un host con punto (`docs.rs/wry`) con `https://`; cualquier otra cosa se busca con `browser.search_url` (`%s`). `Enter` abre, `Esc` sale, `Ctrl+A` selecciona todo, pegar. Icono verde para servidores locales.
  - **Servidores locales**: tira de chips bajo la barra con los puertos que escuchan de todas las pestañas (primero los de la activa); la página de inicio (panel sin página) los lista como botones con el texto «Type a port (3000), a URL or a search…».
  - **Abrir**: el botón Browser y `open_browser` alternan el panel; al abrirlo sin página carga el servidor más reciente de la pestaña activa o da el foco al campo. `Ctrl+clic` en una URL local de la terminal la abre en el panel. Paleta: «Open Port or URL in Browser…» (foco en el campo).
  - **Ayudas de desarrollo**: recarga al reiniciar el servidor (`browser.reload_on_restart`: el servidor de la página vuelve a imprimir su URL y, cuando responde, se recarga); apertura automática con el primer servidor de la pestaña activa (`browser.open_on_detect`, apagado por defecto); contador de errores y avisos de consola, errores no capturados y promesas rechazadas (script inyectado, `browser.capture_console`; tooltip con el último, clic abre DevTools); DevTools; viewports Responsive / Mobile 390 × 844 / Tablet 820 × 1180 centrados; zoom; copiar URL; abrir en el navegador del sistema; borrar datos y recargar. Comandos de paleta `Browser: …`.
  - **Atajos dentro de la página** (la vista tiene el teclado): el script inyectado devuelve `Ctrl+L`/`Cmd+L` (campo), `Ctrl+Shift+B`/`Cmd+Shift+B` (cerrar panel), `F12` (DevTools), `F5`/`Ctrl+R` (recargar) por IPC. Un clic en cualquier otra parte de xlr8 devuelve el teclado a la ventana (`focus_parent`).
  - **Navegación**: `target="_blank"`/`window.open` se cargan en el panel; esquemas que no son web (`mailto:`, enlaces de editores) se pasan al sistema.
  - **Superposiciones**: la vista nativa se dibuja encima de la superficie de wgpu; se oculta mientras la cubren la paleta, Ajustes, Stats, la bienvenida, el diálogo de cierre o un menú que la corta.
  - **Persistencia** en `session.json` (`layout.browser`): abierto, modo, ancho acoplado, rectángulo flotante, URL, viewport y zoom.
  - **Sin panel** (`browser.embedded: false`, sin WebView2, Wayland, o build sin la feature `browser`): el botón abre el navegador del sistema como en el diseño original (1 servidor: directo; 0 o varios: menú con «Open port…»). Un fallo al crear la vista se avisa con un toast una vez y abre la página en el navegador del sistema.
  - **Linux**: GTK se inicializa la primera vez (solo X11, `gdk::set_allowed_backends("x11")`) y su bucle se ejecuta desde `about_to_wait` cada 16 ms mientras se ve una página (cada 480 ms si está oculta; nada si nunca se abrió).
- **Paneles flotantes** (`src/ui/float.rs`, `src/app/float_ui.rs`):
  - Files y Changes pueden salir del lateral: botón «flotar» junto a su campo de búsqueda o `Files: Float / Dock Files and Changes`. El panel flotante tiene su propio selector Files/Changes y su campo de búsqueda; el lateral se queda con Sessions (en `layout.mode: "tabs"` desaparece). El botón Files y `toggle_files` muestran/ocultan el panel flotante.
  - Mover por la cabecera, redimensionar por bordes y esquinas, acoplar desde la cabecera, cerrar. Siempre dentro del área entre la barra superior y la de estado (`FloatRect` en píxeles lógicos). Un clic trae el panel al frente; el navegador flotante y el explorador flotante respetan ese orden salvo la vista web nativa, que se oculta si el explorador está delante y la tapa.
  - La rueda sobre un panel flotante no llega a la terminal.
  - Persistencia en `session.json` (`layout.explorer_mode`, `explorer_float`, `explorer_float_open`).
- **Notificaciones de escritorio** (`src/notifications.rs`, crate `notify-rust`):
  - Fuentes:
    - `OSC 9 ; <mensaje>` (formato iTerm2/Windows Terminal). Si el contenido empieza por dígitos seguidos de `;` (subcomandos de ConEmu, p. ej. `9;4` de progreso), se ignora.
    - `OSC 777 ; notify ; <título> ; <cuerpo>` (formato urxvt/Ghostty). Otros subcomandos de 777 se ignoran.
    - Comando largo: un `CommandRecord` que termina con duración ≥ `notifications.long_command_secs` (10 por defecto; `0` lo apaga). Título «✓ <comando>» o «✗ <comando> · exit N» (comando truncado a 60 caracteres), cuerpo «<duración> · <título de la pestaña>».
  - Los OSC se detectan en el `MarkScanner` del hilo lector (`src/shell/marks.rs`), nueva variante `Mark::Notify`.
  - «Visible» = pestaña activa **y** ventana con foco. Si es visible, no hay notificación ni insignia.
  - Si no es visible: notificación de escritorio, `Window::request_user_attention(Informational)` (parpadeo en la barra de tareas, rebote en el Dock) e insignia (punto `accent`) en la pestaña y en su fila del lateral hasta que la pestaña sea visible.
  - Título por defecto de OSC 9: «xlr8 · <título de la pestaña>». Texto sin caracteres de control, truncado a 200 caracteres. Tope: una notificación por pestaña cada 2 s (las que sobran solo dejan la insignia).
  - `notify-rust` se llama en el hilo `notify-worker` (en Linux la llamada D-Bus bloquea). Un fallo se registra una vez en el log y se sigue solo con insignia y atención.
  - Clic en la notificación: no hace nada en esta spec.
  - `notifications.enabled: false` lo apaga todo; `notifications.osc: false` ignora los OSC y deja el de comando largo.
- **Ajustes** (SPEC 10): página nueva **Session** en `SettingsPage`, con secciones:
  - Restore: `session.restore` (interruptor), `session.max_lines_per_tab` (número, 0–50 000), `session.max_save_delay_secs` (número, 2–60), botón «Clear saved session».
  - Closing: `session.confirm_close` (selector), `session.close_timeout_ms` (número, 500–10 000).
  - Browser: `browser.embedded`, `browser.detect_ports`, `browser.open_on_detect`, `browser.reload_on_restart`, `browser.capture_console` (interruptores), `browser.search_url` (texto).
  - Notifications: `notifications.enabled`, `notifications.osc` (interruptores), `notifications.long_command_secs` (número, 0–3 600).
- **Acciones y atajos** (`src/bindings.rs`, paleta):
  - `open_browser` (`Ctrl+Shift+B` / `Cmd+Shift+B`, título «Toggle Browser») deja de mostrar «coming soon» y alterna el panel del navegador.
  - Nueva `clear_saved_session` sin atajo por defecto; entrada de paleta «Clear Saved Session».
  - Entrada de paleta «Open Port or URL in Browser…» (foco en el campo de dirección; sin panel, el menú con «Open port…»).
  - Entradas de paleta `Browser: Float / Dock`, `Reload`, `Open DevTools`, `Next Viewport`, `Zoom In/Out/Reset`, `Copy URL`, `Open Page in System Browser`, `Clear Data and Reload` y `Files: Float / Dock Files and Changes`.
  - `docs/shortcuts.md` actualizado.
- **Iconos:** el subset Lucide añade `bell`, `rotate-ccw` y `history` si faltan, y para el navegador y los paneles `arrow-left`, `arrow-right`, `rotate-cw`, `smartphone`, `tablet`, `monitor`, `bug`, `panel-right`, `picture-in-picture-2`, `house`; `assets/icons/LICENSE.md` actualizado.
- **Documentación:** `docs/sessions.md` nuevo (qué se guarda, dónde, privacidad, cómo borrarlo, instancias, notificaciones y formatos OSC aceptados), `docs/configuration.md`, `docs/shortcuts.md`, `README.md`.
- **Rendimiento:** `xlr8 --bench session` (ver «Modelo de datos») y resultados en `docs/PERFORMANCE.md`.

**Fuera de alcance (para futuras specs):**

- Restaurar el estado interno de un proceso o relanzar comandos automáticamente.
- MCP o skills para el navegador.
- Sacar el navegador o Files/Changes a una ventana propia del SO (flotan dentro de la ventana de xlr8).
- Navegador integrado bajo Wayland (se usa el navegador del sistema).
- Pestañas, historial o marcadores propios en el navegador integrado; un panel de consola propio (se cuentan los errores y se abre DevTools).
- Guardar la pantalla alternativa de las TUIs.
- Cifrar `session.json` o los `.ansi`.
- Varias ventanas o fusionar sesiones de varias instancias.
- Clic en la notificación que enfoca xlr8 y la pestaña.
- Notificaciones con `OSC 99` (kitty), sonido o acciones en la notificación.
- Detectar puertos sin host en el texto (`Listening on port 3000`) o leyendo los sockets del SO.
- Detectar el apagado o cierre de sesión del SO (`WM_ENDSESSION`, `NSApplicationWillTerminate`) para un guardado final; lo cubre el guardado periódico.
- Registrar un AppUserModelID (Windows) o un bundle (macOS) para que las notificaciones lleven el nombre e icono de xlr8 (SPEC 17, empaquetado).

## Modelo de datos

### Archivos

```text
data_dir/
  session.json            metadatos (JSON, versión 1)
  session.lock            lock de instancia (vacío)
  session.corrupt.json    copia del último session.json inválido (si hubo)
  session/
    3f9a0c1e7b2d4a55.ansi salida de una pestaña (UTF-8 con SGR y OSC 8)
```

### `session.json` (`src/restore/model.rs`)

```rust
pub const SESSION_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
pub struct SessionFile {
    pub version: u32,
    pub saved_at: SystemTime,
    pub clean_shutdown: bool,
    pub window: WindowSnapshot,
    pub layout: LayoutSnapshot,
    pub active_tab: usize,            // índice en `tabs`
    pub tabs: Vec<TabSnapshot>,       // en orden visual
}

pub struct WindowSnapshot {
    pub monitor: Option<String>,      // MonitorHandle::name()
    pub position: Option<(i32, i32)>, // outer_position, píxeles físicos
    pub size: (u32, u32),             // inner_size, píxeles físicos
    pub scale_factor: f64,            // para convertir si el monitor cambió de escala
    pub maximized: bool,
    pub fullscreen: bool,
}

pub struct LayoutSnapshot {
    pub sidebar_open: bool,
    pub sidebar_width: f32,           // lógico
    pub sidebar_section: SidebarSection, // sessions | files | changes
    pub expanded: Vec<ExpandedDirs>,  // tope 50 raíces, 500 rutas por raíz
}

pub struct ExpandedDirs {
    pub root: PathBuf,
    pub dirs: Vec<String>,            // relativas a `root`, '/' como separador
}

pub struct TabSnapshot {
    pub key: String,                  // 16 hex; nombre del .ansi
    pub profile: String,              // id del perfil
    pub custom_title: Option<String>,
    pub osc_title: Option<String>,
    pub cwd: Option<PathBuf>,
    pub view: Option<ViewSnapshot>,
    pub output_lines: u32,            // líneas lógicas del .ansi (0 = sin salida)
    pub blocks: Vec<BlockSnapshot>,
}

pub enum ViewSnapshot {
    File { path: PathBuf, top_line: u32 },
    Diff { path: PathBuf, mode: DiffMode, top_row: u32 },
}

pub struct BlockSnapshot {
    pub command: Option<String>,
    pub cwd: Option<PathBuf>,
    pub started_at: SystemTime,
    pub finished_at: Option<SystemTime>,
    pub duration_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub state: CommandState,          // running | succeeded | failed | interrupted
    /// Líneas lógicas relativas al inicio del .ansi (prompt, inicio de salida, fin).
    pub prompt_line: u32,
    pub output_start: u32,
    pub end_line: u32,
}
```

- Campos nuevos futuros con `#[serde(default)]`; claves desconocidas se ignoran. `version` mayor que `SESSION_VERSION`: arranque limpio.
- Bloques cuyas líneas cayeron fuera de las `max_lines_per_tab` guardadas no se guardan.
- Ejemplo mínimo:

```json
{
  "version": 1,
  "saved_at": {"secs_since_epoch": 1796457600, "nanos_since_epoch": 0},
  "clean_shutdown": true,
  "window": {
    "monitor": "\\\\.\\DISPLAY1",
    "position": [120, 80],
    "size": [1600, 1000],
    "scale_factor": 1.5,
    "maximized": false,
    "fullscreen": false
  },
  "layout": {
    "sidebar_open": true,
    "sidebar_width": 240.0,
    "sidebar_section": "files",
    "expanded": []
  },
  "active_tab": 0,
  "tabs": [
    {
      "key": "3f9a0c1e7b2d4a55",
      "profile": "pwsh",
      "cwd": "C:/Users/me/dev/app",
      "output_lines": 812,
      "blocks": [
        {
          "command": "npm run dev",
          "started_at": {
            "secs_since_epoch": 1796457000,
            "nanos_since_epoch": 0
          },
          "state": "running",
          "prompt_line": 790,
          "output_start": 791,
          "end_line": 811
        }
      ]
    }
  ]
}
```

### Registros restaurados (`src/shell/record.rs`)

```rust
pub struct CommandRecord {
    // …campos actuales…
    pub origin: RecordOrigin,
}

pub enum RecordOrigin {
    Live,
    /// Viene de session.json; `interrupted_on_close` decide la etiqueta.
    Restored { interrupted: Option<InterruptCause> },
}

pub enum InterruptCause { ClosedByXlr8, UncleanExit }
```

- `CommandLog` gana `restore(records, lines)`: inserta los registros restaurados con ids `1..=k` y la numeración en vivo sigue en `k + 1`. Las líneas se traducen a `AbsLine` con el contador del `LineTracker` tras reinyectar.
- `BlockViewport` pinta con `RESTORED_ALPHA` los bloques `Restored` y el separador como un banner con `BlockId::RESTORED_SEPARATOR`.
- El envío al historial de SPEC 09 ignora los registros `Restored`.

### Snapshot de salida (`src/restore/snapshot.rs`)

```rust
/// Una línea lógica ya convertida a texto con SGR y OSC 8.
pub type AnsiLine = Arc<str>;

pub struct TabOutputCache {
    pub first_abs: AbsLine,           // primera línea en caché
    pub lines: VecDeque<AnsiLine>,    // tope `max_lines_per_tab`
    pub columns: usize,               // ancho con el que se generó; un resize la vacía
}

pub fn line_to_ansi(cells: &[Cell], out: &mut String); // emite SGR solo cuando cambia el estilo
```

- Colores: indexados como `38;5;N`/`48;5;N`, RGB como `38;2;R;G;B`; el color por defecto no se emite. Cada línea termina con `\x1b[0m`.
- Caracteres anchos: se emite el carácter una vez (se salta la celda espaciadora).

### Hilo `session-store` (`src/restore/store.rs`)

```rust
pub enum StoreRequest {
    /// Metadatos actuales (los manda el hilo de UI al cambiar algo).
    Meta(Box<SessionMeta>),
    /// La salida de una pestaña cambió.
    OutputDirty { tab: TabId, term: Arc<FairMutex<Term<EventProxy>>>, key: String },
    Resized { tab: TabId },
    TabClosed { key: String },
    /// Guardado final: snapshot de todo, `clean_shutdown: true`, responde `SessionSaved`.
    Final,
    Clear,
}

// src/event.rs (añadido a UserEvent)
pub enum UserEvent {
    // …anteriores…
    SessionSaved,
    SessionCleared,
    PortsChanged { tab: TabId },
    PortProbed { tab: TabId, port: u16, listening: bool },
    Notify { tab: TabId, title: Option<String>, body: String },
    ShutdownProgress { busy: usize },
}
```

- Programa la escritura con `JsonWriter::with_timing(2 s, max_save_delay)`. Un `.ansi` se escribe solo si su pestaña tuvo `OutputDirty` desde la última escritura.
- `OutputDirty` se coalesce por pestaña (como mucho uno pendiente) y lo manda el hilo lector como mucho una vez por segundo.

### Puertos (`src/ports.rs`)

```rust
pub struct DetectedUrl {
    pub url: String,                  // normalizada, lista para abrir
    pub port: u16,
    pub seen: Instant,
    pub state: PortState,
}

pub enum PortState { Checking { attempts: u8 }, Listening }

pub struct PlainLineFilter { /* estado del filtro de escapes + búfer de línea (tope 4 KB) */ }

pub fn scan_line(line: &str) -> SmallVec<[(String, u16); 2]>; // URL normalizada, puerto

pub struct TabPorts { pub urls: Vec<DetectedUrl> } // tope 16; en `Tab`
```

- `MAX_URLS_PER_TAB = 16`, `PROBE_TIMEOUT = 300 ms`, `PROBE_RETRIES = 3`, `PROBE_RETRY_EVERY = 500 ms`.

### Navegador integrado (`src/browser/`)

```rust
// src/browser/mod.rs (lógica pura, con tests)
pub struct BrowserPanel {
    pub open: bool,
    pub mode: PanelMode,              // docked | floating
    pub dock_width: f32,              // lógico; DOCK_WIDTH_RANGE = 320..=1600, por defecto 520
    pub float_rect: Option<FloatRect>,
    pub page: Page,                   // url, title, loading, can_back, can_forward
    pub field: Option<UrlField>,      // el campo de dirección mientras tiene el teclado
    pub device: Device,               // responsive | mobile (390×844) | tablet (820×1180)
    pub zoom: f64,                    // 0.25..=5.0
    pub console: ConsoleCounts,       // errors, warnings, last
    pub reload_pending: Option<u16>,  // recarga tras reiniciar el servidor
    pub unavailable: Option<String>,  // sin motor web: navegador del sistema
}

pub fn resolve_input(input: &str, search_url: &str) -> Option<String>;
pub fn local_port(url: &str) -> Option<u16>;
pub fn clamp_dock_width(width: f32, window_w: f32) -> f32; // deja MIN_TERMINAL_W = 320
pub fn device_viewport(area: Rect, device: Device, scale: f32) -> Rect;
pub const PAGE_SCRIPT: &str;          // consola + atajos → window.ipc.postMessage(JSON)
pub enum PageMessage { Console { level, msg }, Key { k } }

// src/browser/view.rs (cfg(feature = "browser"); sin ella, un stub que siempre falla)
pub struct WebPane { /* wry::WebView hija + WebContext(data_dir/webview) */ }
pub enum BrowserEvent { Loading(String), Loaded(String), Title(String),
                        Message(String), OpenHere(String), External(String) }
pub fn pump();                        // Linux: bucle de GTK
pub const NEEDS_PUMP: bool;

// src/event.rs
UserEvent::Browser(BrowserEvent)
```

### Paneles flotantes (`src/ui/float.rs`)

```rust
pub enum PanelMode { Docked, Floating }          // serde snake_case
pub enum PanelKind { Explorer, Browser }
pub struct FloatRect { x, y, w, h: f32 }         // lógico; MIN_FLOAT = 280 × 220
pub enum FloatPart { Body, Header, Dock, Close, Resize(Edge) }
pub struct FloatDrag { kind, op: DragOp /* Move | Resize(Edge) */, origin, start }
```

### Sesión (`src/restore/model.rs`, `LayoutSnapshot`, campos con `#[serde(default)]`)

```rust
pub explorer_mode: PanelMode,
pub explorer_float: Option<FloatRect>,
pub explorer_float_open: bool,
pub browser: BrowserSnapshot { open, mode, dock_width, float_rect, url, device, zoom },
```

Sin subir `SESSION_VERSION`: un `session.json` anterior se lee con los valores por defecto.

### Cierre (`src/shutdown.rs`)

```rust
pub enum ShutdownState {
    Running,
    /// Esperando a las pestañas ocupadas.
    Stopping { started: Instant, busy: Vec<TabId>, second_ctrl_c_sent: bool },
    /// Esperando `SessionSaved` (tope 1 s).
    Saving { since: Instant },
}

pub struct BackgroundClose { /* sesiones de pestañas cerradas con la secuencia en curso */ }
```

- `SECOND_CTRL_C_AFTER = 300 ms`. Los plazos se miden con `ControlFlow::WaitUntil`, sin dormir el hilo de UI.

### Configuración (`src/config/mod.rs`)

```rust
pub struct Config {
    // …actuales…
    pub session: SessionConfig,
    pub browser: BrowserConfig,
    pub notifications: NotificationsConfig,
}

pub struct SessionConfig {
    pub restore: bool,                // default: true
    pub max_lines_per_tab: u32,       // default: 5_000; 0..=50_000
    pub max_save_delay_secs: u32,     // default: 10; 2..=60
    pub confirm_close: ConfirmClose,  // "never" (default) | "running" | "always"
    pub close_timeout_ms: u32,        // default: 1_500; 500..=10_000
}

pub struct BrowserConfig {
    pub detect_ports: bool,           // default: true
    pub embedded: bool,               // default: true (panel propio; false = navegador del sistema)
    pub open_on_detect: bool,         // default: false
    pub reload_on_restart: bool,      // default: true
    pub capture_console: bool,        // default: true
    pub search_url: String,           // default: "https://duckduckgo.com/?q=%s"; http(s) con %s
}

pub struct NotificationsConfig {
    pub enabled: bool,                // default: true
    pub osc: bool,                    // default: true
    pub long_command_secs: u32,       // default: 10; 0 = apagado; ..=3_600
}
```

- Sin subir `version` de `config.json`: todas las claves tienen default. Valores fuera de rango se limitan con un aviso.
- `schemas/config.schema.json` regenerado; `docs/configuration.md` documenta las tres secciones.

### Acciones y UI

```rust
// src/bindings.rs
pub enum Action { /* … */ OpenBrowser, ClearSavedSession /* nueva */ }

// src/ui/settings/fields.rs
pub enum SettingsPage { /* … */ Session /* nueva, después de Files */ }

// src/ui/state.rs (WidgetId, añadidos)
BlockRerun(u64), BrowserMenuItem(u16), BrowserPortField, CloseDialogButton(u8),
Browser(BrowserPart), Float(PanelKind, FloatPart), FloatSearch, SidebarDetach,

// src/renderer/grid.rs
pub struct ViewportInsets { pub left: f32, pub top: f32, pub bottom: f32, pub right: f32 /* nuevo */ }

// src/app.rs (Prompt, añadidos)
Prompt::BrowserUrl, Prompt::FloatSearch,

// src/ui/palette.rs
PaletteKind::Browser(BrowserCommand),
```

- `Tab` (`src/tabs.rs`) gana `key: String`, `ports: TabPorts` y `attention: bool` (insignia de notificación).

### Benchmark (`src/bench.rs`)

```rust
pub enum BenchKind { Throughput, Drawing, Typing, Files, Session }

pub struct SessionBenchReport {
    pub snapshot_10x5k_ms: f64,          // snapshot completo de 10 pestañas × 5 000 líneas con color
    pub snapshot_incremental_ms: f64,    // 100 líneas nuevas en una pestaña
    pub restore_first_frame_ms: f64,     // arranque con esas 10 pestañas hasta el primer frame
    pub ui_frame_p99_during_save_ms: f64,
    pub throughput_with_scanner_mb_s: f64,
    pub throughput_without_scanner_mb_s: f64,
}
```

## Plan de implementación

1. **Dependencias y esqueleto.** `notify-rust` en `Cargo.toml` (en Linux con `zbus`, sin `dbus` de C). Módulos vacíos `src/restore/`, `src/shutdown.rs`, `src/ports.rs`, `src/notifications.rs`. Medir el tamaño del binario release antes y después en `docs/PERFORMANCE.md`. Build verde en CI.
2. **Configuración.** `SessionConfig`, `BrowserConfig`, `NotificationsConfig` con defaults y límites, esquema, `docs/configuration.md`. Tests de parseo, defaults y límites. Sin efecto visible.
3. **Modelo y archivo.** `SessionFile` y sus tipos, lectura con versión, `session.corrupt.json`, `paths.rs` (`session_file`, `session_dir`, `session_lock`). Tests: ida y vuelta, archivo inválido, versión futura, claves desconocidas.
4. **Lock de instancia.** `session.lock` por SO; la segunda instancia no restaura ni guarda. Test con dos locks en el mismo proceso sobre un directorio temporal.
5. **Serialización de líneas.** `line_to_ansi` y `TabOutputCache`: SGR mínimo, colores indexados y RGB, atributos, OSC 8, anchos dobles, líneas partidas unidas. Test de ida y vuelta: alimentar el ANSI a un `Term` nuevo da las mismas celdas.
6. **Hilo `session-store`.** `StoreRequest`, snapshot por trozos de 1 000 líneas, caché incremental, invalidación por resize, `JsonWriter` con 2 s / `max_save_delay_secs`, `.ansi` atómicos, borrado de huérfanos, `OutputDirty` limitado desde el hilo lector, metadatos desde el hilo de UI. La app guarda pero aún no restaura.
7. **Restauración de pestañas.** Leer `session.json` al arrancar, crear pestañas con perfil y cwd (fallbacks y toast), orden, activa, título, `--profile` añade una pestaña. Ventana: monitor, posición, tamaño, maximizado, pantalla completa. Lateral y sección. Sin salida todavía.
8. **Reinyección de salida.** Prelude en el hilo lector antes de la primera lectura del PTY, saltos de línea para vaciar la pantalla visible, `CommandLog::restore` con `RecordOrigin::Restored`, separador «Session restored», atenuado `RESTORED_ALPHA`, etiquetas de interrupción según `clean_shutdown`, historial que ignora restaurados. Tests: un `Term` con salida restaurada y luego `clear` conserva el scrollback; ids en vivo después de los restaurados.
9. **Vista y árbol restaurados.** Reabrir archivo/diff en su línea, carpetas expandidas por raíz, archivo ausente sin error.
10. **Cierre seguro de la ventana.** `ShutdownState`, detección de ocupadas, `\x03` + segundo a 300 ms + `killpg` en Unix, kill a `close_timeout_ms`, franja «Stopping N processes…», segundo cierre mata al instante, guardado final con `clean_shutdown: true`, espera de `SessionSaved` con tope de 1 s. Test en vivo: `ping -t` / `ping` se cancela con ^C y su registro queda `Interrupted`.
11. **Cierre seguro por pestaña y diálogo.** `BackgroundClose`, `confirm_close` con el modal de SPEC 12 y «Don't ask again». Botón «Rerun» en bloques interrumpidos restaurados.
12. **Clear Saved Session.** Acción, paleta, borrado en `session-store`, `SessionCleared` con toast `Info`.
13. **Escáner de puertos.** `PlainLineFilter`, `scan_line` con `memmem`, normalización de hosts y puntuación, en el hilo lector tras el `MarkScanner`. Tests con salidas reales fijas de Vite (con colores), Next.js, `cargo run` de un servidor axum/actix típico, `python -m http.server`, `[::1]`, sin esquema, y líneas sin URL.
14. **Comprobación de puertos.** Hilo `port-probe`, timeout, IPv4/IPv6, reintentos, re-comprobación al abrir el menú y con `OSC 133;D`, tope 16. Test con un `TcpListener` real en un puerto efímero.
15. **Botón y menú Browser.** Insignia, abrir con 1, menú con varios o 0, «Open port…», `open_browser`, paleta «Open Port in Browser…», `open::that_detached` en hilo, toasts.
16. **Notificaciones.** `Mark::Notify` para OSC 9 (ignorando subcomandos numéricos) y OSC 777 `notify`, comando largo, regla de visibilidad, `notify-worker`, `request_user_attention`, insignia en pestaña y lateral, tope de 1 cada 2 s. Tests del parser OSC y de la regla de visibilidad.
17. **Página de ajustes Session.** Las cuatro secciones, «Clear saved session», aplicación en caliente. Iconos Lucide nuevos.
18. **Benchmark.** `xlr8 --bench session` y resultados en `docs/PERFORMANCE.md`.
19. **Cierre (v0.15.0 original).** `docs/sessions.md`; capturas en `docs/images/spec-14/` (sesión restaurada con separador y bloque interrumpido, menú Browser con dos puertos, franja de cierre, página Session) en xlr8 Dark y xlr8 Light; `README.md`; `CHANGELOG.md` `## [0.15.0]` con enlaces de comparación; `docs/ROADMAP.md` (14 → Implementado y lo fuera de alcance); `docs/shortcuts.md`; versión `0.15.0` en `Cargo.toml`; estado `Implementado`.

**Reestructuración (navegador integrado y paneles flotantes):**

20. **Dependencias.** `wry` 0.57 (última con MSRV 1.85) con `devtools`, opcional tras la feature `browser` (por defecto); `gtk` 0.18 en Linux; CI de Ubuntu instala `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libsoup-3.0-dev`, `libjavascriptcoregtk-4.1-dev`. Iconos Lucide nuevos.
21. **Modelo del navegador.** `src/browser/mod.rs`: `BrowserPanel`, `UrlField`, `ConsoleCounts`, `Device`, `resolve_input`, `local_port`, `clamp_dock_width`, `device_viewport`, `PAGE_SCRIPT`, `PageMessage`. Tests del campo, la resolución de entradas, puertos, consola, viewports, ancho y zoom.
22. **Vista nativa.** `src/browser/view.rs`: `WebPane` sobre `wry` (`build_as_child`, `WebContext` en `data_dir/webview`, IPC, carga, título, navegación, ventanas nuevas), stub sin la feature, GTK y su bucle en Linux.
23. **Panel acoplado.** `ViewportInsets.right`, `chrome_insets` con el ancho acoplado, terminal/bloques/editor/visor estrechados, barra de herramientas, tira de servidores, página de inicio, redimensionado por el borde, `sync_webview` tras cada frame (crear, colocar, ocultar bajo overlays), toasts fuera de la página.
24. **Interacción.** Botón Browser y `open_browser` alternan el panel; campo de dirección (`Prompt::BrowserUrl`, pegar), botones, eventos de la vista, atajos devueltos por la página, `focus_parent` al pulsar en xlr8, `Ctrl+clic` en URLs locales, recarga al reiniciar el servidor, apertura automática, comandos de paleta, `browser.embedded: false` y fallo de creación con el navegador del sistema.
25. **Paneles flotantes.** `src/ui/float.rs` (marco, cabecera, bordes, arrastre con tests), navegador flotante, Files/Changes flotantes (`render_explorer_float`, selector y búsqueda propios, el lateral con solo Sessions, filtros por sección), orden al frente, rueda.
26. **Persistencia y cierre.** `LayoutSnapshot` con navegador y explorador, restauración al arrancar, `config.json`/esquema/página Session, `docs/sessions.md`, `docs/configuration.md`, `docs/shortcuts.md`, README, CHANGELOG, ROADMAP y esta spec.

## Criterios de aceptación

**Sesión y restauración:**

- [ ] Con tres pestañas (pwsh, Git Bash y WSL en Windows; bash, zsh y fish en Linux/macOS) en cwd distintos, cerrar y reabrir xlr8 devuelve las tres en el mismo orden, la misma activa, con su perfil, su cwd y su salida con colores.
- [ ] La ventana vuelve en la misma posición, tamaño y monitor; si ese monitor ya no está, aparece centrada en el principal.
- [ ] El lateral vuelve abierto o cerrado, con su ancho, su sección y las carpetas que estaban expandidas; una pestaña que tenía el visor abierto lo reabre en la misma línea.
- [ ] La salida restaurada aparece atenuada, separada de la nueva por «Session restored · <fecha>», y se puede buscar, seleccionar y copiar.
- [ ] Una pestaña con 20 000 líneas de salida restaura solo las últimas 5 000 (con `session.max_lines_per_tab` por defecto).
- [ ] Un `clear` (o `cls`) justo después de restaurar no borra la salida restaurada del scrollback.
- [ ] Un comando restaurado no aparece dos veces en el historial ni cuenta dos veces en las estadísticas.
- [ ] Matar xlr8 desde el administrador de tareas (o `kill -9`) con salida continua en una pestaña y reabrir muestra la salida de como mucho los últimos 10 s y el bloque en curso con «interrupted · xlr8 did not close cleanly».
- [ ] Un `session.json` corrupto se renombra a `session.corrupt.json`, xlr8 arranca limpio y muestra un toast.
- [ ] Una segunda instancia de xlr8 abierta a la vez arranca sin pestañas restauradas y, al cerrar las dos, `session.json` contiene las pestañas de la primera.
- [ ] Con `session.restore: false` se arranca con una sola pestaña nueva.
- [ ] «Clear Saved Session» borra `session.json` y `session/`; con `session.restore: true` y sin cambios posteriores, reabrir arranca limpio.
- [x] El ANSI generado por `line_to_ansi`, alimentado a un `Term` nuevo, reproduce las mismas celdas (carácter, colores, atributos, enlaces) (test).

**Cierre seguro:**

- [ ] Cerrar xlr8 con `ping -t 127.0.0.1` (Windows) o `ping 127.0.0.1` (Unix) corriendo lo cancela con ^C, guarda y cierra en menos de 2 s; al reabrir el bloque muestra «^C · interrupted when xlr8 closed» y las estadísticas finales de `ping`.
- [ ] Cerrar xlr8 con Claude Code corriendo lo cierra (con el segundo ^C o, si no, matándolo) en menos de 2 s; al reabrir su bloque muestra la etiqueta de interrupción.
- [ ] Un proceso que ignora `SIGINT`/`CTRL_C_EVENT` se mata a los `close_timeout_ms` y la app cierra igualmente.
- [ ] Un segundo clic en cerrar mientras se muestra «Stopping N processes…» cierra al instante.
- [ ] Ningún frame del hilo de UI pasa de 16 ms durante el cierre.
- [ ] Cerrar una pestaña con un comando corriendo la quita al instante y el proceso termina en menos de `close_timeout_ms` (comprobado con el administrador de tareas / `ps`).
- [ ] Con `session.confirm_close: "running"` aparece el diálogo solo si hay procesos corriendo; «Don't ask again» deja `"never"` en `config.json`.
- [ ] «Rerun» en un bloque interrumpido restaurado pone su comando en el editor sin ejecutarlo.

**Navegador (detección):**

- [ ] `npm run dev` de un proyecto Vite muestra el botón Browser con insignia 1; `cargo run` de un servidor que imprime `Listening on http://127.0.0.1:3000` muestra el puerto 3000; `0.0.0.0:8080` se abre como `http://localhost:8080`.
- [ ] Parar el servidor (^C) quita su chip en menos de 1 s tras el `OSC 133;D`.
- [x] Una URL impresa antes de que el puerto escuche aparece cuando empieza a escuchar (dentro de los reintentos).
- [x] `scan_line` detecta las URLs de las salidas fijas de Vite (con colores), Next.js, axum, `python -m http.server` y `[::1]`, y no detecta nada en líneas sin host local (test).
- [x] Ninguna URL fuera de `localhost`/`127.0.0.1`/`0.0.0.0`/`[::1]`/`[::]` se abre desde el menú del navegador del sistema.

**Navegador integrado:**

- [ ] Con el servidor de Vite corriendo, `Ctrl+Shift+B` (`Cmd+Shift+B`) abre el panel a la derecha con la app cargada; la terminal se estrecha y su contenido se reajusta; otra vez lo cierra (también con la página enfocada).
- [ ] Escribir `3000` en el campo y `Enter` abre `http://localhost:3000`; `docs.rs` abre `https://docs.rs`; `rust wry` busca con `browser.search_url`.
- [x] `resolve_input` resuelve puertos, hosts locales (con `0.0.0.0` → `localhost`), URLs, hosts y búsquedas; `local_port` y `UrlField` (test).
- [ ] Atrás, adelante, recargar/detener, DevTools, abrir en el navegador del sistema y el selector de viewport funcionan; Mobile muestra la página a 390 px lógicos centrada.
- [ ] `console.error('x')` en la página muestra la insignia roja con 1; un clic abre DevTools.
- [ ] Con `nodemon`/`cargo watch`, al reiniciar el servidor la página se recarga sola cuando responde.
- [ ] `Ctrl+clic` en `http://localhost:5173/` en la terminal lo abre en el panel.
- [ ] El panel flota con su botón, se mueve por la cabecera, se redimensiona por bordes y esquinas sin salir de la ventana y se vuelve a acoplar.
- [ ] La paleta, Ajustes y el diálogo de cierre se ven completos con el panel abierto (la página se oculta mientras tanto).
- [ ] Cerrar y reabrir xlr8 devuelve el panel en su modo, tamaño, viewport y página.
- [ ] Con `browser.embedded: false` el botón abre el navegador del sistema como antes; sin WebView2 (o en Wayland) aparece un aviso y se usa el navegador del sistema.
- [ ] CPU 0 % en reposo con el panel cerrado o nunca abierto; en Linux, sin despertares de GTK si nunca se abrió.
- [x] `cargo clippy --all-targets` pasa con y sin la feature `browser` (Windows).

**Paneles flotantes:**

- [ ] El botón flotar de Files lo saca del lateral a un panel flotante con selector Files/Changes y búsqueda; el lateral queda con Sessions; `Ctrl+Shift+E` lo muestra/oculta; su botón acoplar lo devuelve al lateral.
- [ ] En el panel flotante el árbol, el filtro, los resultados, Changes y el menú contextual funcionan como en el lateral; la rueda desplaza su lista y no la terminal.
- [x] `FloatRect` se coloca, mueve y redimensiona dentro del área con su tamaño mínimo (test).
- [ ] El estado flotante del explorador se restaura con la sesión.

**Notificaciones:**

- [ ] `printf '\e]9;hola\a'` en una pestaña de fondo muestra una notificación de escritorio «xlr8 · <título>» con «hola» en Windows, macOS y Linux (GNOME o KDE), y la pestaña muestra la insignia hasta activarla.
- [ ] `printf '\e]777;notify;Título;Cuerpo\a'` muestra «Título» / «Cuerpo».
- [ ] La misma secuencia en la pestaña activa con la ventana enfocada no notifica; con la ventana minimizada sí.
- [x] `printf '\e]9;4;1;50\a'` (progreso de ConEmu) no notifica.
- [ ] `sleep 12` (o `Start-Sleep 12`) terminado en una pestaña de fondo notifica «✓ sleep 12» con su duración; `sleep 5` no.
- [ ] Una notificación de Claude Code (OSC 9) cuando espera respuesta llega con la ventana en segundo plano.
- [ ] Con `notifications.enabled: false` no hay notificaciones ni insignias.

**Configuración:**

- [ ] `session`, `browser` (con `embedded`, `open_on_detect`, `reload_on_restart`, `capture_console`, `search_url`) y `notifications` están en `schemas/config.schema.json` (test `schemas_up_to_date`), en `docs/configuration.md` y en la página Session, y se aplican en caliente.
- [x] Valores fuera de rango se limitan con un aviso (test).

**Rendimiento (`xlr8 --bench session`, release, en `docs/PERFORMANCE.md`):**

- [x] `ui_frame_p99_during_save_ms` < 8 ms con 10 pestañas × 5 000 líneas y salida continua en una.
- [x] El snapshot incremental de 100 líneas nuevas tarda menos de 5 ms en `session-store` y el lock del `Term` nunca se mantiene más de 2 ms seguidos.
- [x] `restore_first_frame_ms` no supera en más de 30 ms a `first_frame_ms` sin sesión.
- [x] `throughput_with_scanner_mb_s` es al menos el 97 % de `throughput_without_scanner_mb_s`.
- [ ] CPU 0 % en reposo con la sesión guardada y puertos detectados (sin sondeo periódico).
- [x] `xlr8 --bench` mantiene el frame time p99 < 8 ms con la grid llena.

**Cierre:**

- [ ] `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo build --release` pasan en Windows y Ubuntu (CI) y el build pasa en macOS.
- [x] Versión `0.15.0` en `Cargo.toml`, `## [0.15.0] - fecha` con enlaces de comparación en `CHANGELOG.md`, `README.md`, `docs/sessions.md`, `docs/ROADMAP.md`, `docs/configuration.md` y `docs/shortcuts.md` actualizados.

## Desviaciones aprobadas (implementación)

- **Paso 2:** los 9 campos de la página Session (`SettingsPage::Session`) se añadieron con la configuración, porque el test `every_config_leaf_has_exactly_one_field` exige un control por clave; el Paso 17 completó secciones, botón e iconos (aprobado).
- **Paso 5:** `TabOutputCache` gana `starts` (línea absoluta de inicio de cada línea guardada, para traducir los rangos de los bloques) y `end_abs` (dónde sigue la conversión).
- **Paso 6:** `OutputDirty` lleva la fuente (`Term` y contador de líneas) y el flag de pendiente en vez de `key` (el store saca la clave del meta); `TabClosed` usa `{ tab }`; `SessionMeta` incluye `limits` (`max_lines_per_tab`, `max_save_delay`) para aplicarlos en caliente. Dentro del store las líneas absolutas llevan un origen desplazado (`ORIGIN = 2^40`): al estrechar la ventana el reflow deja las filas más antiguas por debajo de la línea 0. `JsonWriter` gana `set_timing` y `cancel`.
- **Paso 6/18:** el snapshot copia las celdas a un búfer plano reutilizado y bloquea el `Term` por trozos de hasta 1 000 filas **y 64 000 celdas** (`CHUNK_CELLS`): 1 000 filas de 160 columnas tardaban 3,1–3,8 ms y el criterio pide < 2 ms.
- **Paso 8:** `CSI 3 J` se ignora mientras el scrollback guarda la sesión restaurada, hasta que termina el primer comando en vivo; así `clear` (que en bash y pwsh también borra el scrollback) no la borra.
- **Paso 10:** `BlockSnapshot` gana `interrupted_on_close` (opcional en el JSON). Un comando que corría al empezar el cierre y terminó durante él se guarda `Interrupted` con esa marca aunque su código sea 0 (`ping` en Unix sale con 0 tras `Ctrl+C`), y se restaura con «^C · interrupted when xlr8 closed».
- **Paso 10:** en Windows, una pestaña sin integración (no se puede saber si corre algo) recibe los dos `Ctrl+C` y se da por terminada tras el segundo, sin kill (aprobado).
- **Paso 11:** «Don't ask again» escribe `"session.confirm_close": "never"` explícito en `config.json` (el criterio lo pide), aunque sea el valor por defecto.
- **Paso 13:** `scan_line` devuelve `Vec`, no `SmallVec` (sin dependencia nueva; solo reserva memoria en líneas con una URL local).
- **Paso 14:** en vez de `PortsChanged { tab }` hay `PortDetected { tab, url, port }`: el lector avisa a la UI (que necesita la URL para mostrarla «checking…») y la UI encola el sondeo en `port-probe`, que responde `PortProbed`.
- **Paso 15:** el menú Browser es un popup propio con el estilo del menú contextual de SPEC 13 (el genérico no admite estado por fila ni el campo de puerto). Un fallo al abrir llega como `UserEvent::BrowserOpenFailed`.
- **Paso 17:** la página Session añade bajo «Clear saved session» un aviso de privacidad (la tabla de riesgos lo asigna a la página). El separador y la entrada de paleta usan el icono `history`.
- **Paso 18:** las pestañas restauradas que no son la activa se lanzan justo después del primer frame (lanzarlas antes lo retrasaba ~108 ms). El escáner de puertos tiene un camino rápido: una lectura sin ningún host local (cuatro `memmem` con finders preconstruidos) descarta sus líneas terminadas sin filtrarlas; un host partido por una secuencia de escape en mitad de la palabra no se ve por ese camino (los servidores colorean el puerto, no el host).
- **Paso 19:** las capturas de `docs/images/spec-14/` quedan pendientes de tomar a mano; pasan a la SPEC 38.
- **Reestructuración:** el menú propio del paso 15 se conserva solo para `browser.embedded: false` o sin motor web. `open_browser` cambia su título a «Toggle Browser».
- **Reestructuración:** la ayuda de cada campo de ajustes es la doc del campo de `BrowserConfig` (test `help_is_the_doc_comment_and_choices_match_the_schema`).
- **Reestructuración:** el panel solo se ha probado compilando en Windows; Linux (GTK/X11) y macOS se comprueban en CI y quedan como criterio manual (anotado en `docs/ROADMAP.md`).
- **Limitación conocida:** los tooltips de la barra del navegador que caen sobre la página quedan debajo de la vista nativa (anotado en `docs/ROADMAP.md`).
- **Limitación conocida:** en macOS, Cmd+Q sale por el menú por defecto de winit sin `CloseRequested`, así que se salta el cierre seguro (el botón rojo sí lo usa). Corregido en la SPEC 38 (v1.13.1).

## Decisiones

- **Sí:** reinyectar la salida guardada como ANSI en el `Term` nuevo. Los bloques siguen siendo vistas sin copia sobre la grid (SPEC 08): búsqueda, selección, copia, scroll y reflow funcionan sin código nuevo.
- **No:** un almacén aparte de bloques históricos con su propio render. Duplica búsqueda, selección y copia.
- **No:** texto plano sin colores. Pierde fidelidad por poco ahorro.
- **Sí:** reinyectar en el hilo lector antes de la primera lectura del PTY. Mismo hilo que el VT: orden garantizado, y el hilo de UI no lee el archivo.
- **Sí:** empujar la salida restaurada al scrollback con saltos de línea. El repintado inicial de ConPTY y un `clear` del shell solo tocan la pantalla visible.
- **Sí:** solo la pantalla principal. La alternativa es efímera y depende del ancho; la TUI la limpia al salir.
- **Sí:** `session.json` con metadatos y un `.ansi` por pestaña. Con salida continua en una pestaña no se reescriben ni reserializan los MB de las demás.
- **No:** todo en `session.json`. Cada guardado reescribiría 5–6 MB.
- **Sí:** snapshot incremental con caché por línea absoluta. Las líneas del scrollback no cambian salvo con reflow; solo se convierten las nuevas.
- **Sí:** lock del `Term` por trozos de 1 000 líneas desde `session-store`. El hilo lector no espera más de ~2 ms.
- **Sí:** debounce de 2 s con tope de 10 s, configurable. Un crash pierde como mucho 10 s; con 30 s (el defecto de SPEC 09) sería demasiado.
- **Sí:** `clean_shutdown` en el archivo. Distingue «cancelado al cerrar» de «xlr8 se cayó» en la etiqueta del bloque.
- **Sí:** restauración activada por defecto, sin cifrar, con «Clear Saved Session» y `docs/sessions.md` explicando la privacidad. Es lo que pidió el usuario; cifrar sin un llavero del SO no protege de nada.
- **Sí:** con `restore: false` se sigue guardando. Activarlo después recupera la última sesión.
- **Sí:** la primera instancia es dueña con `session.lock`. Evita que dos instancias se pisen; el SO suelta el lock si el proceso muere.
- **No:** «la última en cerrar gana» o un archivo por instancia. Pierde pestañas o exige fusionar.
- **Sí:** lock con `share_mode(0)` en Windows y `flock` en Unix. `File::try_lock` de la std exige Rust 1.89 y el MSRV es 1.85; sin crates nuevos.
- **Sí:** `--profile` restaura y añade su pestaña. Si no restaurara, al cerrar se sobrescribiría la sesión guardada.
- **Sí:** `\x03` por el PTY, un segundo a 300 ms y kill a 1,5 s. ConPTY ya convierte `\x03` en `CTRL_C_EVENT` (test `pty_ctrl_c_interrupts_the_command`); Claude Code necesita dos.
- **No:** `GenerateConsoleCtrlEvent` en Windows. Exige adjuntarse a la consola del hijo desde otro proceso; más frágil y sin ventaja.
- **Sí:** `killpg(SIGINT)` además de `\x03` en Unix. Una TUI en modo raw sin `ISIG` recibe `\x03` como tecla.
- **Sí:** ventana visible con «Stopping N processes…» durante el cierre. El usuario ve por qué tarda; un segundo cierre fuerza.
- **No:** ocultar la ventana al instante. Si un proceso tarda, parece que xlr8 se colgó en segundo plano.
- **Sí:** cierre seguro también al cerrar una pestaña, en segundo plano. Matar al instante deja servidores con puertos o archivos de bloqueo a medias.
- **Sí:** sin diálogo por defecto (`confirm_close: "never"`). El usuario pidió cerrar de forma segura sin fricción; el diálogo es opcional.
- **Sí:** «Rerun» pone el comando en el editor sin ejecutarlo. Relanzar solo es peligroso (comandos con efectos).
- **No:** relanzar automáticamente los comandos interrumpidos.
- **Sí:** textos de la UI en inglés («Session restored», «^C · interrupted when xlr8 closed»). Toda la UI de xlr8 está en inglés; el prompt del plan los daba en español como descripción.
- **Sí (reestructuración):** navegador dentro de xlr8 con la vista web nativa del SO (`wry`). Es lo que pidió el usuario; el motor web del sistema no añade un Chromium al binario (+314,5 KiB en Windows frente a ~150 MB de un motor propio) y no cuesta nada hasta abrir el panel.
- **No:** dibujar la página con wgpu (CEF/Servo offscreen). Decenas de MB, compilación pesada y otra copia por frame.
- **Sí:** `wry` 0.57. La 0.58 exige Rust 1.92 y el MSRV es 1.85.
- **Sí:** barra de herramientas, tira de servidores y página de inicio dibujadas por xlr8. Mismo sistema de diseño que el resto y sin HTML propio.
- **Sí:** la vista se crea con la primera página y se oculta (no se destruye) al cerrar el panel. Reabrir es instantáneo y conserva la página; nunca abrirlo no cuesta nada.
- **Sí:** ocultar la vista bajo la paleta, Ajustes y diálogos. Una vista nativa siempre se dibuja encima de la superficie de wgpu.
- **Sí:** paneles flotantes dentro de la ventana de xlr8, no ventanas del SO. Una ventana aparte para Files/Changes exigiría un segundo renderer y superficie; al ROADMAP.
- **Sí:** script inyectado para la consola y los atajos. La página tiene el teclado; sin él `Ctrl+L`, `Ctrl+Shift+B` y `F12` no llegarían a xlr8.
- **Sí:** en Linux, solo X11 y el bucle de GTK cada 16 ms mientras se ve una página. `wry` no admite la vista hija en Wayland y GTK no despierta el bucle de winit; con el panel cerrado no hay despertares.
- **Sí:** feature `browser` por defecto. Permite compilar sin WebKitGTK en Linux; el botón cae al navegador del sistema.
- **Sí:** escáner de puertos en el hilo lector con su propio filtro de escapes y `memmem`. Vite colorea el puerto dentro de la URL; el texto crudo no la contendría. `memmem` solo analiza las líneas con un host local.
- **No:** reutilizar la regex de `links.rs` en cada línea. Cuesta demasiado en el camino del throughput.
- **No:** leer los sockets del SO para descubrir puertos. Código por SO y no sabe qué pestaña los abrió.
- **Sí:** lista viva por comprobación (al detectar, al abrir el menú y con `OSC 133;D`). Sin sondeo periódico: CPU 0 % en reposo.
- **Sí:** con un puerto el botón abre directo; con varios o ninguno, menú. El caso común es un clic. (Reestructuración: solo sin panel integrado; con él, el botón alterna el panel y los servidores son chips.)
- **No:** persistir los puertos. Tras reabrir, el servidor ya no corre.
- **Sí:** `notify-rust`. Un crate para los tres SO (WinRT, `mac-notification-sys`, D-Bus con `zbus` en Rust puro).
- **No:** llamadas nativas a mano por SO. Más código y fallbacks para lo mismo.
- **Sí:** «visible» = pestaña activa y ventana con foco. Con la ventana minimizada el usuario no ve la pestaña activa.
- **Sí:** `request_user_attention` además de la notificación. Funciona aunque el SO bloquee las notificaciones.
- **Sí:** ignorar `OSC 9` con subcomando numérico. `9;4` es la barra de progreso de ConEmu/Windows Terminal y la usan winget y otras herramientas.
- **No:** clic en la notificación enfoca la pestaña. No es fiable en los tres SO con `notify-rust`; al ROADMAP.
- **Sí:** umbral de comando largo de 10 s. Avisa de builds y tests sin avisar de cada `ls`.
- **Sí:** página de ajustes Session nueva. Restauración, cierre, navegador y notificaciones no encajan en las páginas existentes.

## Riesgos

| Riesgo                                                                                              | Mitigación                                                                                                                     |
| --------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| ConPTY repinta la pantalla al arrancar y borra la salida reinyectada                                | La salida restaurada se empuja entera al scrollback antes del primer byte del PTY; test con `clear`/`cls`.                     |
| El snapshot compite con el hilo lector por el lock del `Term` y baja el throughput                  | Trozos de 1 000 líneas, caché incremental, `OutputDirty` como mucho 1/s; criterio de lock < 2 ms y benchmark.                  |
| `session.json`/`.ansi` contienen secretos impresos en la terminal                                   | Documentado en `docs/sessions.md` y en la página Session; «Clear Saved Session»; `max_lines_per_tab: 0` no guarda salida.      |
| El reflow al restaurar con otro ancho descoloca los rangos de los bloques                           | Se guardan líneas lógicas y los rangos se traducen a `AbsLine` tras reinyectar con el `LineTracker`.                           |
| Un proceso ignora ^C y deja hijos vivos tras matar el shell                                         | Cerrar el PTY manda `SIGHUP` (Unix) y desconecta la consola (Windows); el criterio comprueba con `ps`/administrador de tareas. |
| Sin AppUserModelID ni bundle, las notificaciones salen con nombre e icono genéricos (Windows/macOS) | Aceptado en esta spec; el registro va con el empaquetado de SPEC 17. Se documenta en `docs/sessions.md`.                       |
| El usuario tiene las notificaciones del SO desactivadas o Linux sin servidor de notificaciones      | Fallo registrado una vez en el log; siguen la insignia y `request_user_attention`.                                             |
| Un servidor imprime la URL mucho antes de escuchar                                                  | 3 reintentos cada 500 ms y re-comprobación al abrir el menú y con `OSC 133;D`.                                                 |
| El monitor guardado cambió de escala o ya no existe                                                 | Se guarda `scale_factor` y nombre; si no coincide, tamaño convertido y ventana centrada en el principal.                       |
| El disco está lleno o el directorio de datos no es escribible                                       | `JsonWriter` registra el error y no bloquea; la sesión anterior queda intacta por la escritura atómica.                        |
| Dos instancias en sistemas de archivos de red donde `flock` no funciona                             | El lock falla de forma segura: esa instancia no restaura ni guarda (log).                                                      |
| No hay runtime de WebView2 (Windows 10 antiguos) o se ejecuta en Wayland                            | La creación falla: toast una vez, la página se abre en el navegador del sistema y el botón vuelve al menú original.            |
| La vista nativa tapa menús, tooltips o el explorador flotante                                       | Se oculta bajo overlays y cuando el explorador flotante está delante y la cubre; tooltips: limitación anotada.                 |
| La página se queda con el teclado y xlr8 no recibe atajos                                           | El script devuelve los atajos del navegador por IPC; cualquier clic en xlr8 llama a `focus_parent`.                            |
| El bucle de GTK en Linux despierta la CPU                                                           | Solo con una vista creada: 16 ms con la página visible, 480 ms oculta; nada si nunca se abrió.                                 |

## Qué **no** entra en esta spec

- Restaurar el estado interno de los procesos o relanzar comandos automáticamente.
- MCP o skills; ventanas del SO propias para el navegador o Files/Changes; navegador integrado en Wayland; pestañas o consola propias del navegador.
- Guardar la pantalla alternativa de las TUIs.
- Cifrado de la sesión.
- Varias ventanas o sesiones de varias instancias.
- Clic en la notificación, `OSC 99`, sonido o acciones en notificaciones.
- Detección de puertos sin host o por los sockets del SO.
- Guardado al apagar o cerrar sesión del SO.
- Nombre e icono propios en las notificaciones (SPEC 17).

Cada uno de esos, si llega, va en su propia spec.
