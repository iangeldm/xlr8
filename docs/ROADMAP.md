# Roadmap

Estado de las specs de xlr8 hasta la última planeada. El prompt para generar con `/spec` cada spec pendiente está en [`ROADMAP-SPECS.md`](ROADMAP-SPECS.md).

Estados: `Pendiente` → `Borrador` → `Aprobado` → `Implementado`. Cada spec implementada es una release minor.

| Spec | Tema | Versión | Estado |
| ---- | ---- | ------- | ------ |
| 01 | MVP: una pestaña con el shell por defecto (render GPU, PTY, input, resize) | v0.2.0 | Implementado |
| 02 | Motor de render GPU de alto rendimiento (atlas de glifos, color y atributos completos, daño por línea, DPI, benchmarks, macOS en CI) | v0.3.0 | Implementado |
| 03 | Interacción completa: scrollback, selección, portapapeles, ratón, teclado completo + kitty, enlaces, búsqueda en el output | v0.4.0 | Implementado |
| 04 | Configuración JSON y temas: `config.json`, `themes/*.json`, recarga en caliente, exportar/importar | v0.5.0 | Implementado |
| 05 | Integración con shells (OSC 133/7) y perfiles: pwsh, cmd, Git Bash, WSL, bash, zsh, fish | v0.6.0 | Implementado |
| 06 | Toolkit de UI, barra superior y barra de estado con git (rama, +/−) | v0.7.0 | Implementado |
| 07 | Pestañas, menú lateral (modo "ambos" por defecto), atajos y paleta de comandos | v0.8.0 | Implementado |
| 08 | Bloques por comando y editor de entrada propio (multilínea, modo directo para TUIs) | v0.9.0 | Implementado |
| 09 | Historial inteligente (solo comandos exitosos), autocompletado y estadísticas | v0.10.0 | Implementado |
| 10 | Centro de configuración: ajustes, galería de temas, editor JSON, exportar/importar | v0.11.0 | Implementado |
| 11 | Caracteres de dibujo propios (box drawing, bloques, sextantes, octantes, Braille, Powerline) sin huecos para los logos de TUIs; corrección de cobertura del texto; UI alineada a píxel físico | v0.12.0 | Implementado |
| 12 | Sistema de diseño y pulido visual: tokens, rediseño de todas las superficies, microinteracciones, decoraciones de ventana propias | v0.13.0 | Implementado |
| 13 | Explorador de archivos, visor de código, diff de git y "Abrir en editor" | v0.14.0 | Implementado |
| 14 | Sesiones persistentes, cierre seguro con ^C, navegador integrado (acoplado o flotante), Files/Changes flotantes, notificaciones | v0.15.0 | Implementado |
| 15 | Rediseño visual: temas negro/blanco, paneles laterales, barra superior, logos oficiales, vista de Stats con tareas de IA | v0.16.0 | Implementado |
| 16 | Mosaico de terminales, grupos, ventanas de archivo y diff, panel de herramientas, gestión de sesiones | v0.17.0 | Implementado |
| 17 | Control de versiones integrado: stage por archivo y hunk, commit, ramas, sync, stash, merge/rebase, tags, remotos, grafo, publicar en GitHub, mensaje con IA (OpenRouter) | v0.18.0 | Implementado |
| — | Sin spec ([registro](../specs/registro-sin-spec.md)): ventanas propias (terminales, archivos, diff y panel de herramientas), Configuración en el sitio de los terminales, zoom por defecto, fixes de UI | v0.19.0 | Implementado |
| 18 | Editor de código multipestaña con ayudas locales y guardado atómico, tema de sintaxis Vercel Docs en `xlr8 Dark`/`Light`, CRUD y drag & drop en Files e iconos a color por lenguaje y carpeta | v0.20.0 | Implementado |
| 19 | Validación sintáctica (JSON/TOML/YAML) y linters CLI externos bajo un sistema unificado de diagnósticos | v0.22.0 | Implementado |
| 20 | Optimización de rendimiento, consumo de RAM/VRAM/CPU, arranque, tamaño del binario y autocompletado `Tab` instantáneo (`--bench perf`) | v0.21.0 | Implementado |
| 21 | Release 1.0 multiplataforma: auditoría de rendimiento, binarios, documentación | v1.0.0 | Implementado |
| 22 | Editor fluido: temas de código, fuente e interlineado propios, guías, corchetes, plegado, Astro/MDX/Prisma, iconos y menús contextuales instantáneos | v1.2.0 | Implementado |
| 23 | Visor de imágenes, SVG y PDF con panel de detalles | v1.2.0 | Implementado |
| 24 | Vista previa de Markdown con `Ctrl+Shift+V` | v1.2.0 | Implementado |
| 25 | Pulido visual, optimización de consumo (GPU/RAM/VRAM/binario) y Live Preview HTML | v1.3.0 | Implementado |
| 26 | Inteligencia de código (LSP multilenguaje, Astro, integración con linters) y Snippets por lenguaje | v1.4.0 | Implementado |
| 27 | Personalización total (colores, forma, densidad, paneles, status bar, mosaico), rediseño de xlr8 Dark/Light y maximizado por sesión | v1.5.0 | Implementado |
| 28 | Cliente de APIs: proyectos, carpetas, endpoints, entornos, `{{variables}}`, auth, importar cURL/Postman/OpenAPI | v1.6.0 | Implementado |
| 29 | Remote: terminales desde el teléfono o PC con una PWA en `website/` | v1.7.0 | Implementado |
| 30 | Remote II: historial y favoritos, bloques, gestos y diseño para PC en la web app | v1.9.0 | Implementado |
| 33 | Remote III: archivos, cambios, proyecto y servidores locales desde el teléfono | v1.9.0 | Implementado |
| 31 | Actualizador dentro de la app y correcciones de interfaz y Remote | v1.7.1 | Implementado |
| 32 | Panel de proyecto: comandos guardados, tareas, puertos y procesos, `.env` | v1.8.0 | Implementado |
| 34 | Correcciones y mejoras de interfaz: iconos, un solo gris, alertas y `.env` en Project, transparencia, Remote en el teléfono | v1.10.0 | Implementado |
| 35 | Búsqueda en todo el proyecto, splits manuales, arrastrar archivos a la terminal, utilidades (JWT, base64, regex…) | v1.11.0 | Implementado |
| 36 | Perfiles SSH con integración de shell remota | v1.12.0 | Hecho |
| 37 | Cliente SQL para SQLite y PostgreSQL (opcional) | v1.13.0 | Pendiente |

## Fixes pendientes (patch)

| Fix | Notas |
| --- | ----- |
| Tests en vivo intermitentes con la máquina cargada | `shell::live_tests::pty_close_leaves_no_orphans`, `shell::live_tests::close_interrupt_stops_ping` y `ports::tests::prober_finds_a_listening_port_and_gives_up_on_a_closed_one` fallaron alguna vez durante SPEC 17 y pasaron al repetir; dependen de tiempos. |
| Resaltado del editor sin tocar disco en el hilo de UI | `CommandIndex::lookup` comprueba con `is_file()` los tokens que son rutas explícitas (`./x`) en el hilo de UI (SPEC 08). Moverlo a la caché del `suggest-worker`. |
| Bloque para una línea que es solo un subshell en bash 3.2 (macOS) | `(exit 7)` no crea registro: bash no dispara el trap DEBUG para `( … )` y el respaldo por `HISTCMD` de `__xlr8_precmd` no detecta la línea en el runner de macOS. Diagnosticar `HISTCMD`/`HISTSIZE` allí; el test usa `sh -c 'exit 7'` en macOS mientras tanto (v0.11.2). |
| Tests intermitentes con carga | `session_runs_without_a_window_and_reports_exit` ("no PtyExited within 10 s"), `live_git_repo_tracks_commits_edits_untracked_and_branches`, `pty_ctrl_c_interrupts_the_command` (espera fija de 500 ms antes de `Ctrl+C`) y `pty_close_leaves_no_orphans` fallan a veces con `cargo test` en paralelo en Windows; solos o con `--test-threads=4` pasan (visto en SPEC 11, 12 y 14). `close_interrupt_stops_ping` (SPEC 14) ya repite el `Ctrl+C` como el cierre real. Revisar sus tiempos de espera. |
| Cmd+Q en macOS sin cierre seguro | El menú por defecto de winit sale sin `CloseRequested`, así que Cmd+Q se salta el cierre seguro de SPEC 14 (el botón rojo sí lo usa). Interceptar `applicationShouldTerminate`. |
| Capturas de SPEC 14 | `docs/images/spec-14/` (sesión restaurada con separador y bloque interrumpido, navegador integrado acoplado y flotante con un servidor de Vite, Files flotante, franja de cierre, página Session; xlr8 Dark y Light) pendientes de tomar a mano. |
| Probar las ventanas propias en Linux y macOS | v0.19.0 compila y pasa los tests en Windows, pero las ventanas propias no se probaron a mano antes de publicar; en Linux (X11/Wayland) y macOS solo compila en CI. Revisar la zona de soltar (Wayland no da la posición de las ventanas, así que allí solo se acoplan con el botón o cerrándolas). |
| Probar el navegador integrado en Linux (X11) y macOS | Implementado y compilado en Windows; la parte Linux (GTK y su bucle) y macOS solo se comprueba en CI (SPEC 14). |

## Después de 1.0

| Idea | Notas |
| ---- | ----- |
| Uso de IA de OpenCode en SQLite | Las versiones de OpenCode que guardan en `opencode.db` no se leen en Stats (SPEC 12 lee `storage/message`); requiere SQLite. |
| Precios de modelos actualizables | Stats estima costes con una tabla de precios de lista en el código (SPEC 12); un archivo de precios o su descarga evitaría publicar una versión al cambiar precios. |
| Uso de IA de más herramientas | Copilot CLI, Cursor, Aider y APIs directas no dejan registros que SPEC 12 lea. |
| Identidad visual de xlr8 | Logo nuevo con recursos web y redes (v0.16.0, `assets/logo/`). Faltan el `.desktop` de Linux, el bundle de macOS con `xlr8.icns` (SPEC 18) y capturas actualizadas. |
| Logo de WSL y otros shells | Los perfiles WSL, Zsh y Fish muestran el icono genérico; faltan sus logos oficiales en `assets/brands/`. |
| Files y Changes en lados distintos | v1.5.0 configura el lado (`layout.panels`) y v1.10.0 el ancho (`layout.tools_width`). Files y Changes son pestañas de un mismo panel: no pueden estar en lados distintos a la vez. |
| Redibujado parcial de la UI al teclear | SPEC 12 pedía que teclear en el editor repintara solo el editor; la UI es de modo inmediato y cada frame redibuja todas las superficies (la grid no se reconstruye). La latencia de tecla a present no empeoró (ver `docs/PERFORMANCE.md`). Requiere caché de capas por superficie. |
| Renombrar grupos y mover sesiones entre grupos | v0.17.0 nombra los grupos «Group A», «Group B»…; no se renombran ni se arrastra una sesión a otro grupo. |
| Guardar las ventanas de archivo del mosaico | v1.11.0 guarda el reparto y los tamaños de las terminales de cada grupo; las ventanas de archivo y diff se reabren y entran en el mosaico como ventanas nuevas. |
| Splits: perfil a elegir, disposiciones con nombre y foco por dirección | v1.11.0 divide con el perfil y la carpeta de la ventana enfocada. Tampoco se crea un split soltando una ventana en el borde de otra. |
| Soltar archivos en una terminal en su propia ventana | v1.11.0 pega la ruta en las terminales del mosaico, desde el árbol o desde el sistema. Una terminal separada en su ventana, la lista filtrada y los resultados de búsqueda no son destino ni origen. |
| Blame y anotaciones por línea | Fuera de SPEC 17 (el historial y el diff de cada commit sí están). |
| Rebase interactivo (reordenar, squash, editar commits) | Fuera de SPEC 17. |
| Stage por línea suelta | SPEC 17 hace stage por hunk; los parches parciales por línea quedan para otra spec. |
| Editor de conflictos propio de 3 vías | SPEC 17 resuelve con Ours/Theirs, el editor externo y Mark Resolved. |
| Acciones sobre commits del grafo | Checkout, crear rama aquí, revert, cherry-pick y copiar hash desde el grafo quedan fuera de SPEC 17. |
| Pull requests, issues y revisiones | Fuera de SPEC 17; Publish crea el repo en GitHub con `gh`, sin más integración. |
| Publicar en otros hosts (GitLab, Bitbucket…) | SPEC 17 solo publica en GitHub; los demás, con «Add Remote…». |
| Otros proveedores de IA y otros usos de la IA | SPEC 17 usa OpenRouter solo para el mensaje de commit. |
| Varios repositorios en el panel, submódulos, worktrees, LFS | El panel sigue al repo de la terminal enfocada (SPEC 17). |
| Editar `user.name`, `user.email` y la firma de git | Fuera de SPEC 17: si falta la identidad, se muestra el error de git. |
| Guardar el borrador del commit entre sesiones | SPEC 17 lo guarda en memoria por repo. |
| Prompt de sistema multilínea en Settings | SPEC 17 lo edita en un campo de una línea; los saltos de línea se escriben en la página config.json. |
| Iconos propios de commit, IA, stash, tags y `…` | El subset de Lucide no los tiene; SPEC 17 usa iconos cercanos y los caracteres `✦` y `…`. Hay que ampliar `assets/icons/lucide-subset.ttf`. |
| SFTP, archivos, editor y git remotos | Fuera de SPEC 36; las pestañas SSH solo son terminales. |
| Túneles sin pestaña y reenvíos en vivo | v1.12.0 aplica los reenvíos al conectar (`ControlMaster` no existe en el ssh de Windows). |
| Reconexión automática y `mosh` | Fuera de SPEC 36. |
| Integración en hosts Windows, `nu` y `tcsh`, y en un `ssh` tecleado a mano | Fuera de SPEC 36. |
| `ProxyJump` en el formulario, editar `~/.ssh/config` e importar de PuTTY o Termius | Fuera de SPEC 36; `ProxyJump` funciona desde `~/.ssh/config`. |
| SPEC 36: límites de rendimiento sin cumplir | Binario +480 KB (límite 300), arranque remoto y RSS tras cerrar en Windows (`docs/PERFORMANCE.md`), y pruebas contra un `sshd` real. |
| Búsqueda en el proyecto: índice, varias líneas y Remote | v1.11.0 busca al pulsar `Enter` en los archivos de la raíz, sin índice persistente, sin coincidencias de varias líneas ni lookaround, y no está en Remote. |
| Minimapa en el visor | Fuera de SPEC 13, SPEC 18 y SPEC 22. |
| Pareja de corchetes exacta fuera de pantalla | Las líneas aún sin resaltar cuentan como código (SPEC 22); usar el escáner de `lint::local`. |
| `code-themes/` en exportar e importar ajustes | Fuera de SPEC 22. |
| Medir `context_menu_open` en `--bench perf` | La marca existe (SPEC 22), pero en la primera ejecución no encontró dónde hacer clic. |
| Resultados de `--bench files` | Pendientes de ejecutar en la máquina de referencia (SPEC 13, `docs/PERFORMANCE.md`). |
| Restaurar el estado de los procesos o relanzar comandos | Fuera de SPEC 14: los shells se relanzan y `Rerun` solo pone el comando en el editor. |
| MCP o skills para el navegador | Fuera de SPEC 14. |
| Sacar el navegador o Files/Changes a una ventana propia del SO | SPEC 14 los hace flotar dentro de la ventana de xlr8; una ventana aparte exige un segundo renderer/superficie. |
| Navegador embebido en Wayland | `wry` solo admite la vista hija sobre X11 en Linux; bajo Wayland se usa el navegador del sistema (SPEC 14). |
| Pestañas e historial propio en el navegador integrado | Fuera de SPEC 14: una sola página por ventana. |
| Panel de consola dentro del navegador integrado | SPEC 14 cuenta errores y avisos y abre DevTools; mostrar los mensajes en un panel propio queda fuera. |
| Tooltips y menús de xlr8 por encima de la página | La vista web es nativa y se dibuja sobre la superficie de wgpu; SPEC 14 la oculta mientras la cubre un overlay, pero los tooltips de la barra del navegador quedan debajo de la página. |
| Guardar la pantalla alternativa de las TUIs | Fuera de SPEC 14. |
| Cifrar `session.json` y los `.ansi` | Fuera de SPEC 14: sin un llavero del SO no protege de nada; `docs/sessions.md` explica la privacidad. |
| Varias ventanas o fusionar sesiones de varias instancias | Fuera de SPEC 14: la primera instancia es dueña de la sesión. |
| Clic en una notificación que enfoca xlr8 y la pestaña | No es fiable en los tres SO con `notify-rust` (SPEC 14). |
| Notificaciones `OSC 99` (kitty), sonido o acciones | Fuera de SPEC 14. |
| Detectar puertos sin host (`Listening on port 3000`) o por los sockets del SO | Fuera de SPEC 14; `Open port…` cubre el caso. |
| Guardado final al apagar o cerrar sesión del SO | Fuera de SPEC 14 (`WM_ENDSESSION`, `NSApplicationWillTerminate`); lo cubre el guardado periódico. |
| Nombre e icono de xlr8 en las notificaciones | AppUserModelID en Windows y bundle en macOS, con el empaquetado de SPEC 18. |
| Ligaduras y emoji a color | Medir el impacto en el rendimiento antes. |
| Transparencia en Linux y macOS | v1.10.0 la añade (`appearance.opacity`, `appearance.backdrop`) y se probó solo en Windows con Vulkan. Falta confirmar también el desenfoque en pantalla. |
| Tapar los valores en el diff de un `.env` | v1.10.0 los tapa en el editor y en Remote; el diff de un `.env` que está en git los muestra. |
| Volver a leer la frecuencia del monitor al mover la ventana | SPEC 02 la lee solo al arrancar; al pasar a un monitor de otra frecuencia se mantiene el intervalo antiguo. |
| Auto-scroll al arrastrar una selección fuera de la ventana | Fuera de SPEC 03. |
| Sincronización de ajustes en la nube y tienda de temas | Fuera de SPEC 10. |
| Selector de color 2D (rueda/cuadrado) y cuentagotas | SPEC 10 usa hex + H/S/V. |
| Claves para la corrección de cobertura del texto | SPEC 11 fija gamma 1.8 y contraste 0.5 (DirectWrite); exponerlas solo si hay quejas. |
| Resto de Symbols for Legacy Computing | U+1FB8C–1FBFF (sombreados parciales, dígitos segmentados) y los octantes de esquina de U+1CEA0–1CEAF siguen saliendo de la fuente (SPEC 11). |
| Vista previa de cada fuente de la lista con su tipografía | SPEC 10 previsualiza solo la seleccionada (presupuesto de 50 ms). |
| Restablecer ajustes por categoría | SPEC 10 tiene `↺` por opción y reset global. |
| Deshacer/rehacer de cambios hechos con controles | Fuera de SPEC 10 (el editor JSON sí tiene deshacer). |
| Editar `themes/*.json` como texto | El editor JSON de SPEC 10 es solo para `config.json`. |
| Detectar el portal de escritorio por D-Bus | SPEC 10 comprueba el archivo `.service`; un portal instalado pero sin arrancar cae al diálogo fallido en vez de al fallback. |
| Shift+Insert para pegar | Fuera de SPEC 03. |
| Pedir atención a la ventana (`request_user_attention`) al sonar el bell sin foco | Fuera de SPEC 03. |
| Caps Lock / Num Lock en los modificadores kitty | winit 0.30 no informa de su estado; en win32-input-mode se leen con `GetKeyState`. |
| Comentarios en JSON (JSONC) en `config.json` y temas | `serde_json` no los admite; SPEC 04 usa JSON estricto. |
| Varias combinaciones por acción, atajos de ratón y acordes | SPEC 04 admite una combinación por acción. |
| Cambiar de tema automáticamente con el modo claro/oscuro del SO | Fuera de SPEC 04. |
| Cerrar el aviso de la fila overlay al recargar sin errores | SPEC 04 lo deja visible sus 5 s; el toast de SPEC 06 lo sustituye. |
| Integración en WSL, script propio para `nu` e integración en `cmd.exe` vía `PROMPT` | Fuera de SPEC 05; hoy funcionan en modo clásico (`nu` emite sus propias marcas OSC 133/7). |
| `TERM_PROGRAM` y otras variables de identificación de la terminal | Fuera de SPEC 05. |
| Opciones en `config.json` para ocultar barra superior o barra de estado | Fuera de SPEC 06. |
| Spec de consumo: medir y bajar la memoria en reposo | ~250 MB de RAM en reposo ya en v1.2.0 sin SPEC 23; medir en qué se va antes de tocar. Incluye los fotogramas de las animaciones en RAM y el tamaño del binario (33,6 MB). Sin perder funciones. |
| Mipmaps para imágenes muy reducidas | SPEC 23 filtra en lineal sin mipmaps; una foto grande ajustada puede verse dentada. |
| Contador de VRAM de imágenes en `--bench perf` | SPEC 23 pide medir los 256 MB ahí; `Renderer::image_bytes` existe, falta el escenario. |
| Autocompletado asistido por IA | Opcional; nunca por defecto. |
| Flags por subcomando (`git commit --amend`), workspaces de Cargo, `justfile` y otros gestores de tareas | Fuera de SPEC 09. |
| Filtros de `Ctrl+R` por proyecto o directorio; editar o borrar entradas sueltas del historial | Fuera de SPEC 09. |
| Patrones de exclusión del historial configurables | SPEC 09 solo excluye los comandos con espacio inicial. |
| Sincronizar el historial entre máquinas | Fuera de SPEC 09; hoy se mueve con `--export-settings` / `--import-settings`. |
| Scroll con la rueda en el popup de `Tab` y popup "cargando" en carpetas aún sin caché | SPEC 09 hace scroll solo con el teclado; el primer `Tab` en una carpeta no listada pide el listado y el siguiente ya completa. |
| Autoactualización integrada | Comprobación de nuevas versiones y descarga automática desde la app (fuera de SPEC 21). |
| Firma de código y notarización | Certificado Authenticode en Windows y Apple Developer ID + notarización en macOS (fuera de SPEC 21). |
| Publicación en gestores de paquetes | `winget`, `Homebrew`, `AUR`, `Flathub` y `crates.io` (fuera de SPEC 21). |

## Remote II

Implementada en la [SPEC 30](../specs/30-remote-ii-comandos-bloques-y-escritorio.md). Queda fuera, sin spec prevista: editar o borrar el historial desde el teléfono y la salida de bloques con colores.
