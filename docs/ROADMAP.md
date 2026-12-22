# Roadmap

Specs pendientes de xlr8 después de v1.13.0. El prompt de cada una para `/spec` está en [`SPEC-PLAN.md`](SPEC-PLAN.md). Lo ya publicado está en [`CHANGELOG.md`](../CHANGELOG.md) y en [`specs/`](../specs/); las ideas descartadas de este archivo siguen en el historial de git.

Estados: `Pendiente` → `Borrador` → `Aprobado` → `Implementado`.

| Spec | Tema | Versión | Tipo | Estado |
| ---- | ---- | ------- | ---- | ------ |
| 38 | [Fixes pendientes](#38--fixes-pendientes) | v1.13.1 | Patch | Pendiente |
| 39 | [Mejoras de interfaz y de funciones](#39--mejoras-de-interfaz-y-de-funciones) | v1.14.0 | Minor | Pendiente (lista abierta) |
| 40 | [Edición en los diffs](#40--edición-en-los-diffs) | v1.15.0 | Minor | Pendiente |
| 41 | [Revisión de código](#41--revisión-de-código) | v1.15.1 | Patch | Pendiente |
| 42 | [Extensiones](#42--extensiones) | v1.16.0 | Minor | Pendiente |
| 43 | [Optimización de consumo](#43--optimización-de-consumo) | v1.16.1 | Patch | Pendiente |
| 44 | [Auditoría de seguridad](#44--auditoría-de-seguridad) | v1.16.2 | Patch | Pendiente |

Criterio de versión: patch si solo corrige o mejora por dentro, minor si añade funciones compatibles, major si rompe la compatibilidad. Si una spec acaba añadiendo una función o una opción de configuración, pasa a minor y se corren las siguientes.

Con la 44 se da por terminado el proyecto. Después, solo correcciones, actualización de dependencias y lo que se decida añadir.

## 38 · Fixes pendientes

| Fix | Notas |
| --- | ----- |
| Tests intermitentes con la máquina cargada | `pty_close_leaves_no_orphans`, `close_interrupt_stops_ping`, `prober_finds_a_listening_port_and_gives_up_on_a_closed_one`, `session_runs_without_a_window_and_reports_exit` («no PtyExited within 10 s»), `live_git_repo_tracks_commits_edits_untracked_and_branches` y `pty_ctrl_c_interrupts_the_command` (espera fija de 500 ms antes de `Ctrl+C`) fallan a veces con `cargo test` en paralelo; solos o con `--test-threads=4` pasan. Revisar sus tiempos de espera. |
| Resaltado del editor sin tocar disco en el hilo de UI | `CommandIndex::lookup` comprueba con `is_file()` los tokens que son rutas explícitas (`./x`) en el hilo de UI. Moverlo a la caché del `suggest-worker`. |
| Bloque para una línea que es solo un subshell en bash 3.2 (macOS) | `(exit 7)` no crea registro: bash no dispara el trap DEBUG para `( … )` y el respaldo por `HISTCMD` de `__xlr8_precmd` no detecta la línea en el runner de macOS. Diagnosticar `HISTCMD`/`HISTSIZE` allí; el test usa `sh -c 'exit 7'` en macOS mientras tanto. |
| Cmd+Q en macOS sin cierre seguro | El menú por defecto de winit sale sin `CloseRequested`, así que Cmd+Q se salta el cierre seguro (el botón rojo sí lo usa). Interceptar `applicationShouldTerminate`. |
| Capturas de SPEC 14 | `docs/images/spec-14/`: sesión restaurada, navegador acoplado y flotante, Files flotante, franja de cierre y página Session, en xlr8 Dark y Light. Se toman a mano. |
| Probar las ventanas propias en Linux y macOS | Solo se comprueban en CI. Revisar la zona de soltar: Wayland no da la posición de las ventanas, así que allí solo se acoplan con el botón o cerrándolas. Necesita esas máquinas. |
| Probar el navegador integrado en Linux (X11) y macOS | La parte Linux (GTK y su bucle) y macOS solo se comprueba en CI. Necesita esas máquinas. |

## 39 · Mejoras de interfaz y de funciones

Lista abierta: aquí se añade lo que aparezca antes de crear la spec.

| Punto | Notas |
| ----- | ----- |
| OpenRouter: error 404 con algunos modelos | «anthropic/claude-haiku-5.5:batch cannot be used with the chat/completions endpoint». La lista de modelos ofrece las variantes `:batch`, que ese endpoint no admite: `parse_models` (`src/ai/models.rs`) no las filtra. Quitarlas también de la caché ya guardada y avisar si el modelo configurado es una de ellas. |
| Iconos de SQL demasiado grandes | Igualarlos al resto de paneles. |
| El scroll de la terminal vuelve solo a donde estaba | Al subir, a veces salta de vuelta, como con un imán. Encontrar la causa antes de corregir. |
| Files: Tree y Search | Mejorar el cambio entre los dos. El atajo de la búsqueda sigue siendo `Ctrl+Alt+F`. |
| Stats más atractivo y menos genérico | La IA ocupa tres páginas (AI usage, Models y Tasks): unirlas en una bien organizada. |
| La carpeta de la barra de estado no abre | Al hacer clic en el directorio actual, abajo, no pasa nada útil. Reproducir y corregir: el clic llama a `open_cwd_folder` y el menú de al lado a `open_cwd_menu` (`src/app/files_ui.rs`). Desde ahí se debe poder elegir gestor de archivos o editor. |
| Antigravity IDE no se detecta | Se instala en `Programs\Antigravity IDE\bin\antigravity-ide.cmd` y `src/files/editors.rs` solo busca `Programs\Antigravity\bin\antigravity.cmd`. Añadir la ruta y el nombre nuevos. |
| Diseño: logo de cada editor | El icono de cada editor es su logo oficial, bien adaptado: mismo tamaño y peso visual que los demás iconos, nítido a cualquier escala y legible en temas claros y oscuros. En `assets/brands/` ya están Cursor y Antigravity. |
| Menú contextual de Files | «Move to Trash» y «Delete Permanently» quedan como dos franjas rojas seguidas. Rediseñarlo sin perder ninguna de las dos acciones. |

## 40 · Edición en los diffs

Editar el archivo directamente en la ventana de diff, como en VS Code, para retocar un detalle sin abrirlo aparte. El lado nuevo tiene lo mismo que el editor de Files: lint y diagnósticos, ayuda de tipos, autocompletado, ayuda en los imports, snippets, deshacer y guardado. Va en su propia spec porque la 39 ya está cargada y el diff es hoy una vista de solo lectura. Va antes de la 41 para que la revisión de código la incluya.

## 41 · Revisión de código

Inspección de todo el código para simplificar, quitar lo que no se usa y corregir errores, sin cambiar funciones, diseño ni experiencia de uso. Si algo hace la interfaz más rápida, mejor.

## 42 · Extensiones

Una vista con icono en la barra superior para activar y desactivar las funciones opcionales, al estilo de VS Code. Todo viene incluido en el programa, sin descargas. Lo desactivado no aparece en la interfaz y no carga código propio, hilos ni memoria, así que desactivar mejora el rendimiento.

Una instalación nueva trae activos la terminal, Files, Changes con control de versiones y Project; el resto se activa desde la vista. Quien actualice conserva activo lo que ya usaba.

El tamaño del binario no baja con esto: las funciones desactivadas siguen dentro.

## 43 · Optimización de consumo

Encontrar la causa de los picos al hacer clic y usar algunas funciones (GPU al 20 % y CPU al 10 %) y bajar el consumo sin que se note en funciones, diseño ni uso. Va después de la 42 para medir con las extensiones activadas y desactivadas.

| Pendiente de specs anteriores | Notas |
| ----------------------------- | ----- |
| Memoria en reposo | 245 MB de RSS en v1.13.0. |
| Redibujado completo de la UI | Cada frame redibuja todas las superficies, también al teclear. |
| Memoria tras cerrar SQL y SSH, y binario | Límites sin cumplir en las SPEC 36 y 37 (`docs/PERFORMANCE.md`). |
| Mediciones pendientes | `--bench files`, `context_menu_open` y la VRAM de imágenes en `--bench perf`, y repetir `idle_cpu_pct` y la exportación de SQL con la máquina libre. |

## 44 · Auditoría de seguridad

Auditoría de todo el proyecto con la skill [`security-audit`](https://github.com/cloudflare/security-audit-skill) de Cloudflare y corrección de lo que encuentre. Prioridad: Remote, porque quien entre puede ejecutar comandos en el PC. Va al final para cubrir todo lo anterior.
