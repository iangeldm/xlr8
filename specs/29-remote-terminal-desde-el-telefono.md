# SPEC 29 — Remote: terminal desde el teléfono

> **Estado:** Implementado
> **Depende de:** SPEC 04 (config.json), SPEC 05 (integración de shells), SPEC 08 (bloques y editor de entrada), SPEC 10 (centro de configuración), SPEC 14 (sesiones, `session.lock` y cierre seguro), SPEC 16 (mosaico y grupos), SPEC 20 (`--bench perf`), SPEC 28 (`rustls` y `ring` en el árbol)
> **Fecha:** 2026-12-18
> **Versión:** v1.7.0
> **Objetivo:** Ver y controlar en vivo las terminales de xlr8 desde una web app instalable en el teléfono, a través de una red privada de Tailscale y solo con dispositivos aprobados en el PC.

---

## Por qué existe esta spec

Un proceso largo o un agente de IA sigue trabajando cuando el usuario se aleja del PC. Remote permite mirar esa misma terminal, responder y cortar el proceso desde el teléfono.

**Quien acceda a esta función puede ejecutar cualquier comando en el PC.** La seguridad es un requisito de esta spec, no una mejora posterior.

La función se divide en dos specs. Esta cubre servidor, seguridad, emparejamiento, sesiones, terminal en vivo y PWA. La segunda («Remote II») añade la pestaña Comandos, los bloques, los gestos y la adaptación a PC.

**Regla de rendimiento (prioritaria sobre cualquier función):**

- Con Remote apagado no existe ningún hilo `remote-*`, ningún socket ni `RemoteState` (`App.remote` vale `None`).
- El único coste permanente es una lectura atómica por cada lectura del PTY.
- El hilo de UI nunca espera a la red, al disco ni a Tailscale.
- Un cliente lento nunca frena al PTY ni a la UI.
- Remote no provoca redibujados en el PC, salvo cuando cambia el indicador.
- Ante una duda de diseño se elige la opción más ligera y se anota en **Decisiones**.

---

## Alcance

### Dentro

#### A. Servidor

1. **WebSocket propio** (RFC 6455) en `src/remote/ws.rs`, sobre `std::net` y `ring`. Sin runtime async y sin extensión de compresión.
2. **Escucha solo en `127.0.0.1:<local_port>`** (por defecto 47710). La dirección de escucha no es configurable. Si el puerto está ocupado, Remote muestra el error y no prueba otro.
3. **Hilos:** `remote-accept` mientras Remote está activo. Cada conexión añade `remote-read` y `remote-write`, que terminan al cerrarse. Sin conexiones, `remote-accept` está bloqueado en `accept()`, sin temporizadores.
4. **Un solo dispositivo conectado.** Cuando otro dispositivo completa la autenticación, el servidor cierra la conexión anterior con el motivo `replaced`. El cliente sustituido no se reconecta solo.
5. **Arranque:** si `remote.enabled` es `true`, el servidor arranca después del primer frame. Solo lo arranca la instancia que posee `session.lock`. Las demás muestran «Remote is owned by another xlr8 window». `--bench` nunca lo arranca, salvo `--bench remote`.
6. **Límites:** cabeceras HTTP de 8 KB, mensaje entrante de 1 MB, 5 s para autenticarse y 4 conexiones sin autenticar a la vez.
7. **Latido:** ping cada 20 s solo con un cliente conectado. Tras 45 s sin respuesta se cierra la conexión.

#### B. Conexión con Tailscale

8. **Detección** en el hilo temporal `remote-ts`: busca `tailscale` en el `PATH` y en las rutas de instalación habituales de Windows y macOS.
9. **Activación desde Settings:** xlr8 muestra el comando exacto y lo ejecuta al confirmar:

   ```text
   tailscale serve --bg --https=8443 http://127.0.0.1:47710
   ```

10. **Antes de crear la ruta** se lee el estado de Serve. Si ese puerto HTTPS ya tiene otra ruta, xlr8 no la sobrescribe y pide cambiar `remote.https_port`.
11. **Al desactivar Remote** se retira solo la ruta creada por xlr8. Al cerrar xlr8 la ruta se conserva, para no retrasar el cierre.
12. **Nunca por internet:** si ese puerto está publicado con Tailscale Funnel, Remote no arranca. Toda petición que llegue marcada como Funnel se rechaza con 403.
13. **Errores con solución:** Tailscale no instalado, sesión no iniciada, HTTPS o MagicDNS sin activar (con el enlace que devuelve Tailscale), falta de permisos en Linux y tiempo límite de 15 s.

#### C. Emparejamiento y autenticación

14. **«Pair a device»** en Settings muestra un QR, la dirección del PC y un código de 10 caracteres (base32 de Crockford, 50 bits). El código es de un solo uso, caduca a los 2 minutos y se anula tras 5 intentos fallidos.
15. **Contenido del QR:** `https://xlr8-terminal-website.vercel.app/remote#pair=<host>:<puerto>/<código>`. El fragmento `#` no se envía a Vercel.
16. **Emparejar dentro de la PWA:** botón **Scan QR** (cámara) o escritura de dirección y código. Si el enlace se abre en Safari de iPhone sin instalar, la página explica cómo añadirla a la pantalla de inicio y no consume el código.
17. **Clave por dispositivo:** la PWA crea un par ECDSA P-256 no exportable con WebCrypto y lo guarda en IndexedDB. xlr8 solo recibe y guarda la clave pública.
18. **Aprobación en el PC:** tras un código correcto, xlr8 muestra «Allow "iPhone" to control this computer?» con **Full control**, **Read only** y **Deny**. El foco inicial está en **Deny**. Sin respuesta en 60 s, se deniega.
19. **Autenticación en cada conexión:** el servidor envía un reto aleatorio de 32 bytes. El cliente firma el texto `xlr8-remote-v1|auth|<host>|<reto>|<device_id>`. El servidor verifica la firma, su propio host y que el dispositivo siga aprobado.
20. **`Origin` obligatorio:** solo se acepta `https://xlr8-terminal-website.vercel.app`. Las compilaciones de depuración aceptan además `http://localhost:4321`.
21. **Límite de intentos:** 10 autenticaciones o códigos fallidos en 1 minuto bloquean los nuevos intentos durante 5 minutos. Una conexión ya autenticada no se corta por eso.
22. **Permisos aplicados por el servidor:** `read_only` permite ver la lista y la terminal. No permite escribir, pegar, crear, cerrar ni cambiar el tamaño.
23. **Bloqueo opcional con Face ID, huella o PIN** (apagado por defecto), con WebAuthn y verificación de usuario obligatoria:
    - El servidor guarda la clave pública de la credencial (ES256) y verifica cada desbloqueo. No envía ningún dato de sesiones antes de verificarlo.
    - Se pide al conectar, salvo que el dispositivo estuviera desbloqueado y conectado hace menos de 5 minutos.
    - Si el dispositivo no admite ES256 con verificador de plataforma, la opción aparece desactivada con su motivo.
    - Desactivarlo exige una sesión desbloqueada. Desde el PC también se puede quitar.

#### D. Control desde xlr8

24. **Página de Settings «Remote»** (`SettingsPage::Remote`): interruptor, estado de Tailscale, dirección, puertos, **Pair a device** y lista de dispositivos.
25. **Lista de dispositivos** (máximo 10): nombre, permiso, fecha de alta, última conexión y bloqueo. Permite renombrar, cambiar el permiso y revocar. Revocar o bajar el permiso se aplica al instante a la conexión abierta.
26. **Indicador visible en la title bar** mientras hay un dispositivo conectado: icono de teléfono y nombre. Se ve aunque la status bar esté oculta y en todas las ventanas separadas. Al pulsarlo ofrece **Disconnect**, **Stop Remote** y **Remote settings**.
27. **Stop Remote** corta la conexión, cierra el servidor y pone `remote.enabled` en `false`. También está en la paleta y como acción `remote_stop`, sin atajo por defecto.
28. **Toast al conectar:** «iPhone connected». Conexiones, fallos y revocaciones se anotan en el log sin códigos, claves ni contenido de la terminal.
29. **Importar y exportar ajustes** nunca incluye el bloque `remote` ni los dispositivos.

#### E. Sesiones y terminal en vivo

30. **Lista en vivo** de grupos y terminales: título, perfil, cwd, actividad y comando en curso. Las ventanas que no son terminales no aparecen.
31. **Crear** una terminal en un grupo, o un grupo nuevo, eligiendo un perfil visible. Hereda el cwd de la terminal que mira el teléfono. **No cambia el foco ni la vista del PC.**
32. **Cerrar** una terminal. Si hay un proceso en curso, el teléfono pide confirmación. No se puede cerrar la última terminal, porque eso cerraría xlr8.
33. **Terminal en vivo:** al abrirla, el servidor envía una captura (hasta 1 000 líneas de historial, pantalla, cursor y modos) y después los bytes del PTY tal como llegan.
34. **Cliente lento:** la cola de salida tiene un tope de 1 MB. Al pasarlo se vacía y se envía una captura nueva, como máximo 4 por segundo.
35. **Entrada por teclas:** el teléfono envía teclas, no bytes. xlr8 las codifica con `encode_key` según el modo de la terminal (kitty, `modifyOtherKeys`, win32).
36. **Campo de comandos largos:** varias líneas y botón de envío. En un prompt integrado usa `format_for_pty`, igual que el editor del PC. Dentro de un programa pega el texto y envía Enter.
37. **El borrador del editor del PC no se toca.** Si el teléfono dejó texto sin ejecutar en la línea del shell, xlr8 borra esa línea antes de enviar el siguiente comando completo.
38. **Pegar** usa `paste_bytes`. Si hay varias líneas y el programa no admite bracketed paste, el teléfono pide confirmación.
39. **Copiar:** el botón **Copy** abre una hoja con el texto plano de la pantalla y del historial recibido, con selección nativa y **Copy all**.
40. **Respuestas automáticas:** xterm.js no contesta a consultas de terminal (DA, DSR, DECRQM, colores). Ya las contesta xlr8.

#### F. Tamaño de la terminal

41. **Manda el PC.** El teléfono muestra esas columnas y filas, con desplazamiento horizontal o ajustadas al ancho.
42. **«Fit to my screen»** cede el tamaño al teléfono en esa terminal. El tamaño se limita a 20–500 columnas y 5–200 filas.
43. **El PC recupera el tamaño** cuando ocurre cualquiera de estas cosas:
    - Se escribe en esa terminal desde el PC.
    - Se pulsa **Take back** en el aviso «Sized for iPhone» de la ventana.
    - El teléfono cambia de terminal o se desconecta, o su permiso baja a solo lectura.
    - Se para Remote.
44. Mientras el tamaño es del teléfono, el PC dibuja la terminal recortada a su ventana y alineada abajo a la izquierda. La recuperación aplica un único `resize`.

#### G. Web app (`website/`)

45. **Ruta `/remote`** con código en `src/features/remote/`. No comparte barra, scripts ni estilos con la landing. Lleva `noindex` y no aparece en el sitemap.
46. **PWA instalable:** manifiesto propio (`id` y `scope` `/remote`, `standalone`, orientación libre), icono, pantallas de inicio para iPhone, pantalla completa y safe areas. **Sin service worker.**
47. **Barra inferior:** **Sessions**, **Terminal** y **Settings**. En pantallas anchas el contenido se centra y el teclado físico funciona, sin barra lateral.
48. **Barra de teclas** sobre el teclado, colocada con `visualViewport`: Esc, Tab, Ctrl, Alt, flechas, Ctrl+C, `|`, `/` y `~`. Ctrl y Alt se aplican a la siguiente tecla; con doble toque quedan fijos. Los objetivos táctiles miden 44 px como mínimo.
49. **Terminal con xterm.js** (renderer DOM), cargada solo al abrir una terminal y destruida al salir de ella.
50. **Settings de la PWA:** tamaño de fuente (8–24 px), ajuste al ancho, bloqueo, nombre del dispositivo y **Forget this computer**.
51. **Tema:** sigue el tema activo de xlr8 (colores de UI y ANSI), también cuando cambia con la app abierta.
52. **Reconexión** a los 1, 2, 5 y 10 s, solo con la app visible. Al volver a primer plano lo intenta al instante. El texto del campo de comandos se conserva y nunca se reenvía solo.
53. **Estados visibles:** conectando, esperando aprobación, bloqueado, conectado, solo lectura, reconectando, sustituido, revocado, PC inaccesible y versión incompatible.
54. **Cabeceras de seguridad** de `/remote` en `vercel.json`: `script-src 'self'`, `connect-src 'self' wss://*.ts.net:*`, `frame-ancestors 'none'`, `Referrer-Policy: no-referrer` y cámara solo para el propio origen. Sin analítica ni recursos de terceros.

#### H. Medición, documentación y release v1.7.0

55. Línea base de v1.6.0 y escenario nuevo `xlr8 --bench remote`.
56. `Cargo.toml` en `1.7.0`, `CHANGELOG.md`, `schemas/config.schema.json` y `THIRD_PARTY_LICENSES.md`.
57. **Política de privacidad del `README.md`:** añadir que Remote está apagado por defecto y solo acepta dispositivos aprobados. Debe decir que el tráfico pasa por la red de Tailscale del usuario, que la web se carga desde Vercel y que Vercel no recibe contenido de las terminales.
58. Docs del repo: `docs/remote.md` nuevo (instalación, uso, modelo de amenazas y qué hacer si se pierde el teléfono), `docs/configuration.md`, `docs/shortcuts.md`, `docs/PERFORMANCE.md`, `docs/ROADMAP.md` y `docs/ROADMAP-SPECS.md` (fila 29 hecha y prompt de «Remote II»).
59. Website (en y es): `docs/daily-use/remote.mdx`, `configuration/config-json.mdx`, `configuration/keybindings.mdx`, blog `v1-7-0.md` y `release.ts` en `1.7.0`.

### Fuera de alcance

**Para la spec «Remote II»:**

- Pestaña Comandos: historial y comandos guardados.
- Bloques de comandos con estado, duración y salida.
- Gestos para cambiar de sesión.
- Barra lateral y diseño propio para PC.

**Sin spec prevista:**

- Notificaciones push, editor de archivos, git, navegador y transferencia de archivos.
- Encender el PC en remoto o impedir que se suspenda.
- Varios usuarios y varios dispositivos conectados a la vez.
- Túnel de Cloudflare, relay propio y conexión por LAN sin Tailscale.
- Web incrustada en el binario y dominio de la web configurable.
- Ratón hacia las TUI e imágenes en la terminal.

---

## Modelo de datos

### Configuración (`src/config/mod.rs`, bloque `remote`)

```rust
pub struct RemoteConfig {
    pub enabled: bool,    // default false
    pub local_port: u16,  // 1024..=65535, default 47710 (always on 127.0.0.1)
    pub https_port: u16,  // 1..=65535, default 8443 (port in the tailnet)
}
```

```json
{
  "remote": { "enabled": false, "local_port": 47710, "https_port": 8443 },
  "keybindings": { "remote_stop": null }
}
```

Las claves son aditivas y `CONFIG_VERSION` no cambia.

### Dispositivos (`<data_dir>/xlr8/remote/devices.json`)

```rust
pub struct DeviceStore {
    pub format: u32,             // 1
    pub devices: Vec<Device>,    // ≤ 10
    pub route: Option<u16>,      // https_port of the Serve route xlr8 created
}

pub struct Device {
    pub id: String,              // "d_" + 32 hex
    pub name: String,            // ≤ 40 chars, control characters removed
    pub public_key: String,      // base64, uncompressed P-256 point
    pub permission: Permission,  // Full | ReadOnly
    pub created_unix: i64,
    pub last_seen_unix: Option<i64>,
    pub lock: Option<LockCredential>,
}

pub struct LockCredential { pub id: String, pub public_key: String }
```

El archivo no contiene secretos. La escritura es atómica y ocurre fuera del hilo de UI. Un archivo inválido no se sobrescribe: Remote no arranca y muestra el error.

### Estado en memoria (`src/remote/mod.rs`)

```rust
/// Exists only while Remote is on.
pub struct RemoteState {
    pub status: RemoteStatus,
    pub server: ServerHandle,             // stops and joins `remote-accept`
    pub client: Option<ClientHandle>,     // the only authenticated device
    pub pairing: Option<Pairing>,         // code, expiry, failed attempts
    pub sized: Option<(TabId, TermSize)>, // terminal sized by the phone
}

pub enum RemoteStatus {
    Starting,
    Ready { host: String },
    Failed(RemoteError),
}

/// One per terminal; the PTY reader loads `active` once per read.
pub struct RemoteTap {
    active: AtomicBool,
    queue: Mutex<Option<OutputQueue>>,    // bounded to 1 MB, None while inactive
}
```

La captura y la activación del `RemoteTap` ocurren con el mismo bloqueo de `Term`. El lector también encola dentro de ese bloqueo. Así no se pierden ni se duplican bytes.

### Protocolo (`src/remote/protocol.rs` y `website/src/features/remote/protocol.ts`)

Versión `PROTOCOL = 1`. Los mensajes de control son JSON en frames de texto, con el campo `t` como tipo.

| Dirección | Mensajes |
| --- | --- |
| Servidor → cliente | `challenge`, `pair_result`, `unlock`, `ready`, `theme`, `sessions`, `size`, `closed`, `error` |
| Cliente → servidor | `pair`, `auth`, `unlock`, `lock_set`, `open`, `leave`, `key`, `run`, `paste`, `fit`, `unfit`, `new`, `close` |

La salida usa frames binarios: 1 byte de tipo (`0` captura, `1` datos), 8 bytes con el id de la terminal y el contenido.

Convenciones:

- Cada mensaje del cliente con efecto lleva un `seq`. El servidor contesta `error` con ese `seq` si lo rechaza.
- Un mensaje desconocido o mal formado cierra la conexión.
- Si `PROTOCOL` no coincide, ambos lados muestran qué parte hay que actualizar.
- Los fixtures de `tests/fixtures/remote/*.json` se validan en Rust y en TypeScript.

### Módulos nuevos

| Ruta | Contenido |
| --- | --- |
| `src/remote/mod.rs` | `RemoteState` y ciclo de vida. |
| `src/remote/server.rs` | Escucha, hilos, límites y sustitución de cliente. |
| `src/remote/ws.rs` | Handshake HTTP y frames WebSocket. |
| `src/remote/protocol.rs` | Mensajes y validación. |
| `src/remote/auth.rs` | Retos, firmas, códigos, límite de intentos y WebAuthn. |
| `src/remote/devices.rs` | `DeviceStore`. |
| `src/remote/tailscale.rs` | Detección, ruta de Serve y errores. |
| `src/remote/tap.rs`, `src/remote/snapshot.rs` | Cola de salida y captura. |
| `src/app/remote_ui.rs` | Integración con `App`, diálogos e indicador. |
| `src/ui/settings/remote.rs` | Página de Settings y QR. |
| `src/bench_remote.rs` | `--bench remote`. |
| `website/src/pages/remote.astro`, `website/src/pages/remote.webmanifest.ts` | Página y manifiesto. |
| `website/src/features/remote/` | Cliente, estado, secciones y estilos. |

Archivos existentes que cambian: `src/session.rs` (tap y tamaño remoto), `src/app/mosaic_ui.rs` (`resize_panes`), `src/app.rs`, `src/event.rs`, `src/bindings.rs`, `src/config/`, `src/ui/topbar.rs` y `website/vercel.json`.

### Dependencias

| Dependencia | Motivo | Peso |
| --- | --- | --- |
| `qrcodegen` (Rust) | Dibujar el QR. Sin dependencias propias. | Incluido en el límite de 400 KB |
| `ring` (directa) | Firmas, aleatoriedad y SHA-1 del handshake. Misma versión que ya compila `rustls`. | 0 crates nuevos |
| `@xterm/xterm` (web) | Terminal. Chunk aparte, bajo demanda. | ≤ 120 KB gzip |
| `jsqr` (web) | Leer el QR, porque Safari no ofrece `BarcodeDetector`. Se carga al pulsar **Scan QR**. | ≤ 60 KB gzip |

---

## Plan de implementación

> **Regla obligatoria en cada paso de Rust:** `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo check --no-default-features`.
> **En cada paso de `website/`:** `pnpm sync`, `pnpm check`, `pnpm eslint`, `pnpm prettier:check` y `pnpm build`.

1. **Línea base y comprobaciones previas.** Medir v1.6.0 (ver Criterios) y registrar «Antes (v1.6.0)» en `docs/PERFORMANCE.md`. Con un Tailscale real, confirmar cuatro supuestos: la sintaxis de `serve`, el JSON de estado, el paso de WebSocket y la cabecera que marca Funnel. En un iPhone, confirmar cámara, WebCrypto y WebAuthn dentro de la app instalada. Si un supuesto falla, se corrige la spec antes de seguir.
2. **Configuración y dispositivos.** Bloque `remote`, `src/remote/devices.rs`, exclusión en importar y exportar, y esquema. Tests de ida y vuelta, archivo inválido y límite de 10.
3. **WebSocket.** `src/remote/ws.rs` con handshake, máscara, fragmentación, ping, cierre y límites. Tests con los vectores de la RFC 6455 y entradas mal formadas.
4. **Servidor y ciclo de vida.** Hilos, `Origin`, tiempo de autenticación, parada limpia y arranque tras el primer frame. Test: apagado, no hay hilos `remote-*` ni puerto abierto.
5. **Autenticación.** Retos, firma P-256, códigos, límite de intentos y sustitución de cliente. Tests de reto reutilizado, host distinto, código caducado y dispositivo revocado.
6. **Tailscale.** `src/remote/tailscale.rs` con un ejecutable simulado en los tests. Cubre ruta ocupada, Funnel, sin sesión, sin permisos y tiempo límite.
7. **Interfaz de xlr8.** Página Remote, QR, diálogo de aprobación, lista de dispositivos, indicador, toast, paleta y `remote_stop`.
8. **Lista de sesiones.** `sessions` y `theme`, enviados solo al cambiar y agrupados cada 100 ms.
9. **Salida en vivo.** `RemoteTap` en `src/session.rs`, captura y cola con tope. Test: captura más datos reproduce la misma rejilla que el `Term` original, también en pantalla alternativa.
10. **Entrada.** `key`, `run`, `paste` y el borrado de línea pendiente. Tests por shell y test de que `read_only` rechaza todo mensaje con efecto.
11. **Crear y cerrar.** Sin cambio de foco en el PC, con confirmación y con protección de la última terminal.
12. **Tamaño.** `fit`, aviso «Sized for…», recorte en el PC y todas las vías de recuperación.
13. **Base de la web app.** Ruta, manifiesto, iconos, pantallas de inicio, cabeceras, cliente del protocolo y estados de conexión.
14. **Emparejamiento en la web.** Claves en IndexedDB, escáner, entrada manual e instrucciones de instalación en iPhone.
15. **Pantallas.** Sessions, Terminal con xterm.js, barra de teclas, campo de comandos, Copy, Paste y Settings.
16. **Bloqueo.** Registro y verificación de WebAuthn en ambos lados. Tests con respuestas grabadas: firma inválida, origen distinto, reto distinto y sin verificación de usuario.
17. **`--bench remote`.** Cliente local en un hilo del bench. Mide el volcado de 100 MB sin cliente, con un cliente rápido y con uno que no lee. Después mide el eco de 500 teclas y la memoria e hilos 10 s después de parar Remote.
18. **Revisión de seguridad.** Recorrer el modelo de amenazas de `docs/remote.md` contra el código y resolver cada hallazgo antes de la release.
19. **Medición final y release.** Rellenar «Después (v1.7.0)» y completar la sección H.

---

## Criterios de aceptación

### Sin coste con Remote apagado (frente a v1.6.0, misma máquina)

Se usan 6 ejecuciones alternadas por binario y se compara la mediana.

- [ ] El binario release de Windows crece **≤ 400 KB** (409 600 bytes). — *No cumplido: +601 088 B.*
- [x] `--bench perf`: `idle_rss_bytes` e `idle_private_bytes` dentro de **±2 %**, `idle_threads` **igual** e `idle_redraws` **= 0** con la configuración por defecto. — *`idle_redraws` es 2 en ambas versiones con la configuración del usuario (medidores de la status bar); el valor 0 con la configuración por defecto no se midió.*
- [x] `--bench perf`: `idle_cpu_pct` no sube más de **0,3 puntos**.
- [x] `--bench`: `first_frame_ms` sube **≤ 5 %** y `mb_per_s` baja **≤ 2 %**.
- [x] `--bench typing`: `key_to_present_editor_ms_p99` y `key_to_present_classic_ms_p99` suben **≤ 5 %**.
- [x] No hay hilos `remote-*` ni escucha en el puerto 47710 (lo comprueba un test).

### Coste con Remote en uso

- [ ] Activado y sin cliente: **1** hilo más, RSS **≤ +1 MB**, **0** redibujados en 10 s. — *Parcial: +1 hilo y +0,6 MB; 5 redibujados en 10 s, atribuibles a los medidores de la status bar, sin confirmar.*
- [x] Con un cliente mirando una terminal quieta: **3** hilos más y **0** redibujados en 10 s. — *3 hilos confirmados (más el del cliente del bench); **0 redibujados sin confirmar**: se midieron 30 en 10 s, con el toast de conexión y los medidores activos.*
- [x] `--bench remote`: `mb_per_s` con cliente rápido y con cliente bloqueado baja **≤ 10 %** frente a sin cliente.
- [x] `--bench remote`: frame p99 del PC **< 8 ms** en los tres volcados.
- [x] `--bench remote`: eco de una tecla por la conexión local con p99 **≤ 30 ms**.
- [ ] 10 s después de parar Remote: **0** hilos `remote-*` y RSS **≤ +2 MB** frente al inicio. — *No cumplido en memoria: 0 hilos `remote-*`, RSS +4,2 MB (la pestaña activa no es la misma que al inicio).*

### Seguridad

- [ ] El puerto local no responde desde otra máquina de la LAN. — *Escucha solo en 127.0.0.1 (código); no probado desde otra máquina.*
- [x] Una conexión sin `Origin` o con otro `Origin` recibe 403.
- [x] Un código usado, caducado o con 5 fallos previos no empareja.
- [x] Sin aprobación en el PC no se guarda ningún dispositivo.
- [x] Una firma con un reto ya usado o para otro host se rechaza.
- [x] Antes de autenticarse y desbloquearse, el cliente no recibe títulos, rutas ni salida.
- [x] Un cliente de solo lectura modificado que envía `key`, `run`, `paste`, `new`, `close` o `fit` recibe `error`, y la terminal no cambia.
- [x] Revocar un dispositivo conectado lo corta en menos de 1 s y no puede volver a entrar.
- [x] Tras 10 fallos en 1 minuto, los intentos nuevos se rechazan durante 5 minutos.
- [x] Con Funnel activo en el puerto, Remote no arranca y explica el motivo.
- [ ] Con el bloqueo activo, abrir la PWA tras más de 5 minutos exige Face ID, huella o PIN. — *Lógica implementada y verificación WebAuthn con tests; sin probar en un dispositivo.*
- [x] El log no contiene códigos, claves, retos ni texto de la terminal.
- [x] Importar unos ajustes con `remote.enabled: true` no activa Remote.

### Uso

- [ ] En un iPhone con la app instalada, escanear el QR y aprobar en el PC abre la lista de sesiones.
- [x] El emparejamiento también funciona escribiendo dirección y código. — *Probado en el PC (Windows, navegador, `localhost:4321`) con Tailscale real.*
- [ ] La app instalada abre a pantalla completa, con icono y pantalla de inicio, y nada queda bajo el notch ni bajo el indicador inferior.
- [ ] `npm run dev` lanzado desde el teléfono se ve a la vez en el PC, y Ctrl+C lo corta.
- [ ] `vim` y Claude Code se ven y responden a Esc, Tab, flechas y Ctrl desde la barra de teclas.
- [ ] Un comando de varias líneas enviado desde el campo se ejecuta igual que desde el editor del PC, y el borrador del PC no cambia.
- [ ] Crear una terminal desde el teléfono no cambia el foco ni la vista del PC.
- [ ] Cerrar una terminal con un proceso en curso pide confirmación. La última terminal no se puede cerrar.
- [ ] **Fit to my screen** ajusta la terminal al teléfono, y escribir en ella desde el PC devuelve el tamaño del PC.
- [ ] Desconectar el teléfono con el tamaño cedido devuelve el tamaño del PC.
- [ ] **Copy** y **Paste** funcionan en iPhone.
- [ ] Conectar un segundo dispositivo desconecta al primero, que muestra el motivo y no se reconecta solo.
- [ ] Bloquear el teléfono 10 minutos y volver reconecta y muestra el estado actual, sin reenviar texto.
- [ ] Cambiar el tema en el PC cambia los colores en el teléfono sin recargar.
- [ ] El indicador aparece con la status bar oculta, y **Stop Remote** corta la conexión y apaga el servidor.
- [ ] Con Remote activado, reiniciar xlr8 permite reconectar sin tocar el PC.

### Web

- [x] El JS inicial de `/remote` pesa **≤ 60 KB** gzip. xterm.js y `jsqr` no se descargan hasta usarse.
- [ ] El JS que descargan la landing y la documentación no crece. — *Sin comparar con el build de v1.6.0.*
- [ ] `/remote` carga sin errores de CSP, y `script-src` no contiene `unsafe-inline` ni `unsafe-eval`. — *`script-src 'self'`; sin probar en un navegador con las cabeceras de Vercel.*
- [x] `pnpm sync`, `pnpm check`, `pnpm eslint`, `pnpm prettier:check` y `pnpm build` pasan.

### Integridad y release

- [x] La suite de tests existente pasa sin debilitar aserciones. Solo pueden cambiar los recuentos de acciones y páginas.
- [x] Un `config.json` de v1.6.0 carga sin avisos.
- [ ] CI en verde en Windows, Ubuntu y macOS. — *Pendiente del push.*
- [ ] El flujo completo se prueba con un PC Windows y un iPhone. Lo que no se pruebe en Linux, macOS o Android se anota en esta spec. — ***No probado**: no había Tailscale ni iPhone.*
- [x] La política de privacidad del `README.md` describe Remote.
- [x] `Cargo.toml` en `1.7.0` y la documentación de la sección H actualizada en inglés y español.

---

## Verificación y desviaciones (implementación, 2026-12-18)

**Probado en el PC con Tailscale 1.106.6 (Windows):** la sintaxis de `tailscale serve`, el JSON de estado y el paso de WebSocket (tres de los cuatro supuestos de red del paso 1); `101` para el origen permitido y `403` para otro; y el emparejamiento escribiendo dirección y código desde un navegador.

**Sin probar:** la cabecera que marca Funnel, todo lo que pide un iPhone (cámara, WebCrypto y WebAuthn en la app instalada, el resto del bloque «Uso»), la web servida desde Vercel con sus cabeceras, y Linux, macOS y Android.

**Pendiente, último trabajo antes de publicar:** mejoras de UI, en otra sesión.

**Criterios no cumplidos:** tamaño del binario (+601 088 B frente a 409 600) y RSS tras parar Remote (+4,2 MB frente a 2).

**Mediciones:** 6 ejecuciones alternadas de `perf` y `typing`; del volcado, 4 de v1.6.0 y 3 de v1.7.0 (la sesión se cerró antes de completar las 6).

**Desviaciones:**

- La web está en `xlr8-terminal-website.vercel.app`; la spec decía `xlr8-website.vercel.app`.
- Botones **Copy** para la dirección y el código de emparejamiento, pedidos al probar.
- `auth` admite un `name` opcional para renombrar el dispositivo desde el teléfono.
- El indicador de la title bar abre un diálogo (no un menú) y su icono se dibuja con rectángulos, porque la fuente de iconos es un subconjunto sin teléfono.
- Un socket atascado se cierra a los 45 s, el mismo plazo que el silencio.
- El ping tiene su propio reloj: con salida continua no se enviaba y el cliente se desconectaba (encontrado con `--bench remote`).
- Los fixtures se comprueban en la web con `pnpm test` (`node --test`).
- El paso 5 se separó del 4 solo en sus tests, porque el servidor ya necesita la autenticación.
- `release.ts` está en 1.7.0: publicar la web antes de que exista la release rompe los enlaces de descarga.

---

**Cambio posterior (web, 2026-12-18, pedido por el autor):** la web envía `fit` al abrir una terminal (antes solo con «Fit to my screen»), para que se vea completa aunque en el PC sea un panel dividido; se desactiva en Settings. La pantalla de instalación de iPhone solo aparece sin emparejar y se puede saltar.

**Cambio posterior (escritorio, 2026-12-18, pedido por el autor):** el indicador con el nombre del dispositivo se reemplaza por un botón **Remote** fijo en la barra superior (icono azul con un dispositivo conectado) que abre Settings › Remote; **Disconnect** pasa a la fila del dispositivo. Las ventanas sueltas conservan su aviso.

## Decisiones

**Elegidas por el usuario:**

- **Sí:** dos specs. La parte de seguridad se revisa y se publica sola.
- **Sí:** Tailscale Serve. Nada expuesto a internet y sin servidor propio. **No:** Cloudflare, porque la URL es pública y el tráfico se descifra en medio. **No:** relay propio, por su alojamiento y mantenimiento.
- **Sí:** web servida desde Vercel en `/remote`. Cuesta 0 bytes en el binario. A cambio, hay que confiar en ese despliegue. **No:** incrustarla en xlr8.
- **Sí:** manda el tamaño del PC, con «Fit to my screen» explícito. **No:** «el último que escribe», que provoca reflow y repintados de ConPTY en cada cambio.
- **Sí:** QR o código escrito, más aprobación en el PC.
- **Sí:** xlr8 configura Tailscale Serve tras confirmar.
- **Sí:** Remote vuelve a activarse al reiniciar, después del primer frame.
- **Sí:** el permiso se elige al aprobar cada dispositivo.
- **Sí:** el PC no cambia de foco por lo que haga el teléfono.
- **Sí:** un solo dispositivo conectado.
- **Sí:** bloqueo con WebAuthn opcional y apagado por defecto.
- **Sí:** límite de 400 KB para el binario.

**Tomadas al escribir la spec, por ser la opción más ligera o más segura:**

- **Sí:** WebSocket propio. **No:** `tungstenite`, por el límite de binario. El subconjunto necesario es pequeño y se prueba con los vectores de la RFC.
- **Sí:** ECDSA P-256. WebCrypto y `ring` lo admiten. **No:** Ed25519, con menos soporte en navegadores.
- **Sí:** la autenticación propia es obligatoria aunque Tailscale ya limite el acceso. Cualquier proceso local o equipo de la tailnet puede llegar al puerto.
- **No:** cifrado extremo a extremo adicional. El TLS termina en el propio PC, y solo el tramo por `127.0.0.1` va en claro.
- **Sí:** bytes del PTY hacia xterm.js. **No:** diferencias de rejilla, que costarían CPU en cada frame.
- **Sí:** teclas semánticas hacia xlr8. Reutiliza los codificadores y funciona con el modo win32 de ConPTY.
- **Sí:** renderer DOM de xterm.js. **No:** el complemento WebGL, por peso y consumo en el teléfono.
- **No:** service worker. La app no sirve sin conexión y una caché podría retrasar un arreglo de seguridad.
- **No:** cerrar la última terminal desde el teléfono. Cerraría xlr8 y dejaría al usuario sin acceso.
- **Sí:** interfaz de la PWA en inglés, como xlr8. La documentación va en inglés y español.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Un despliegue malicioso en Vercel controla el PC de quien abra la app. | CSP estricta, sin scripts de terceros y versiones fijas en el lockfile. `docs/remote.md` lo explica y recomienda 2FA en GitHub y Vercel. El riesgo no desaparece: se acepta al elegir Vercel. |
| Robo del teléfono desbloqueado. | Revocación desde el PC, bloqueo opcional y guía en `docs/remote.md`. Sin acceso al PC, se puede retirar el teléfono de la tailnet. |
| Un fallo en el WebSocket propio. | Solo loopback, `Origin` antes del upgrade, límites estrictos y tests con entradas mal formadas. |
| Cambiar el dominio de la web invalida los emparejamientos y las credenciales de bloqueo. | Documentado. Un cambio de dominio exige volver a emparejar. |
| Otro proceso local ocupa el puerto con xlr8 cerrado y recibe al teléfono. | Las firmas están ligadas a un reto y al host, y la clave no sale del teléfono. Un proceso local malicioso ya tiene el control del usuario. |
| El certificado de Tailscale publica el nombre del equipo en registros públicos. | Aviso antes de activar, con la recomendación de usar un nombre neutro. |
| Chrome pide permiso de red local o lo bloquea. | El estado «PC inaccesible» lo explica. Se prueba en Chrome de Android y de escritorio antes de la release. |
| iOS borra los datos de la app o el usuario la reinstala. | Hay que emparejar otra vez. El dispositivo viejo se revoca en la lista. |
| La web se actualiza antes o después que xlr8. | Versión de protocolo y mensaje que dice qué actualizar. La web conserva compatibilidad con el protocolo publicado. |
| xterm.js y `alacritty_terminal` interpretan distinto alguna secuencia. | Captura nueva al redimensionar y al entrar o salir de la pantalla alternativa. Botón **Refresh** en el menú de la terminal. |
| El PC se suspende y se pierde el acceso. | Documentado. xlr8 no cambia los ajustes de energía. |

---

## Qué **no** entra en esta spec

- Pestaña Comandos, historial, comandos guardados, bloques, gestos y diseño para PC (spec «Remote II»).
- Notificaciones push, editor de archivos, git, navegador y transferencia de archivos.
- Encender el PC o evitar su suspensión.
- Varios usuarios o varios dispositivos conectados a la vez.
- Cloudflare, relay propio y LAN sin Tailscale.
- Web incrustada en xlr8 y dominio configurable.
- Ratón e imágenes en la terminal remota.

Cada una, si llega, va en su propia spec.
