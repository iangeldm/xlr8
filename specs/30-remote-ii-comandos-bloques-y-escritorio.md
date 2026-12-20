# SPEC 30 — Remote II: comandos, bloques, gestos y escritorio

> **Estado:** Implementado
> **Depende de:** SPEC 29 (Remote), verificada con Tailscale y un teléfono reales; SPEC 08 (bloques), SPEC 09 (historial)
> **Fecha:** 2026-12-18
> **Versión:** v1.9.0
> **Objetivo:** Completar la web app de Remote con historial y favoritos a un toque, los bloques de cada comando, gestos para cambiar de sesión y un diseño para PC con barra lateral.

---

## Por qué existe esta spec

La SPEC 29 permite ver y escribir en una terminal. En un teléfono, escribir un comando repetido o encontrar la salida del anterior sigue siendo incómodo.

**Regla de rendimiento (prioritaria):**

- Con Remote apagado el coste sigue siendo el de la SPEC 29: ningún hilo, ningún socket y una lectura atómica por lectura del PTY.
- Sin pedirlo desde el teléfono no se envía historial ni bloques.
- El hilo de UI nunca espera a la red ni al disco.
- El modelo de seguridad de la SPEC 29 no cambia.

---

## Alcance

### Dentro

#### A. Comandos

1. Pestaña **Commands** en la barra inferior, entre Terminal y Settings.
2. **Historial:** se piden hasta 100 entradas del historial de xlr8, ordenadas como `Ctrl+R` (frecency respecto al proyecto de la terminal abierta), con un campo de filtro. El filtro lo resuelve xlr8.
3. Tocar una entrada la copia al campo de comandos. No se ejecuta hasta pulsar **Send**.
4. **Favoritos:** estrella en cada entrada. Se guardan en el teléfono (`localStorage`), no en el PC, y se ven sin conexión. **Forget this computer** los borra.
5. **Solo control total:** un dispositivo `read_only` no puede pedir el historial. El historial abarca proyectos y terminales que no están abiertos.
6. Si el historial está en pausa o desactivado, la pestaña lo dice.

#### B. Bloques

7. En la terminal, un botón alterna entre **Live** y **Blocks**.
8. **Blocks** lista los últimos 50 comandos de esa terminal: texto, estado, código de salida, duración y cwd.
9. Al tocar un bloque se pide su salida como texto plano, con un máximo de 500 líneas y 256 KB (se conserva el final y se avisa del recorte). Si ya salió del historial de la terminal, se dice.
10. Acciones: **Copy command**, **Copy output** y **Run again** (copia el comando al campo).
11. Disponible también en `read_only`, salvo **Run again**.
12. Sin integración de shell, la vista explica por qué está vacía.
13. Mientras **Blocks** está abierta, los cambios de estado llegan agrupados cada 500 ms.

#### C. Gestos

14. Deslizar en horizontal sobre la barra de título de la terminal pasa a la sesión anterior o siguiente, en el orden de la lista.
15. El gesto no se activa sobre la terminal, que conserva su desplazamiento horizontal.

#### D. Escritorio

16. A partir de 900 px de ancho: barra lateral con grupos y sesiones, terminal a la derecha, sin barra inferior.
17. En escritorio la barra de teclas y la captura del teclado táctil se ocultan; las teclas físicas van a la terminal con foco.
18. Atajos solo dentro de la web: `Alt+↑` / `Alt+↓` cambian de sesión.

#### E. Protocolo

19. `PROTOCOL = 2`. xlr8 1.8 acepta clientes 1 y 2. La web acepta servidores 1 y 2.
20. Con un servidor 1, la web oculta **Commands** y **Blocks** y no envía mensajes nuevos (un mensaje desconocido cierra la conexión).

### Fuera de alcance

- Comandos guardados con nombre y `{{variables}}`: van en el Panel de proyecto (SPEC 31).
- Editar o borrar el historial desde el teléfono.
- Salida de bloques con colores.
- Todo lo marcado como «sin spec prevista» en la SPEC 29.

---

## Modelo de datos

### Protocolo 2

| Dirección | Mensaje | Campos |
| --- | --- | --- |
| Cliente → servidor | `history` | `seq`, `tab`, `query` (≤ 200 caracteres) |
| Cliente → servidor | `blocks` | `seq`, `tab`, `on` |
| Cliente → servidor | `output` | `seq`, `tab`, `block` |
| Servidor → cliente | `history` | `seq`, `entries: [{command, project}]`, `paused` |
| Servidor → cliente | `blocks` | `tab`, `integrated`, `items: [{id, command, state, exit, duration_ms, cwd}]` |
| Servidor → cliente | `output` | `seq`, `tab`, `block`, `text`, `truncated`, `gone` |

`history` exige control total. `blocks` y `output` se permiten en `read_only`.

En el PC no se guarda ningún dato nuevo. En el teléfono: `favorites: string[]` (máximo 100).

---

## Plan de implementación

> En cada paso de Rust: `fmt`, `clippy -D warnings`, `test` y `check --no-default-features`.
> En cada paso de `website/`: `pnpm sync`, `check`, `eslint`, `prettier:check`, `test` y `build`.

1. **Línea base** de v1.7.0 (`--bench perf`, `--bench remote`, tamaño del binario).
2. **Protocolo 2** en Rust y TypeScript, con fixtures y compatibilidad en ambos sentidos.
3. **Historial** en xlr8: petición, filtro, orden y permiso. Tests de `read_only` y de tope.
4. **Bloques** en xlr8: lista, avisos agrupados y salida con sus topes. Test de bloque salido del historial.
5. **Pestaña Commands** con favoritos.
6. **Vista Blocks.**
7. **Gestos.**
8. **Diseño de escritorio.**
9. **Revisión de seguridad**, medición final, documentación (en y es) y release.

---

## Criterios de aceptación

- [x] Con Remote apagado, `--bench perf` y `--bench` dentro de los márgenes de la SPEC 29 frente a v1.7.0.
- [x] El binario de Windows crece ≤ 100 KB.
- [x] Sin pedirlo, el cliente no recibe historial ni bloques.
- [x] Un cliente `read_only` modificado que pide `history` recibe `error`.
- [ ] Pedir el historial o una salida no produce redibujados en el PC.
- [x] Construir la respuesta de `output` de 500 líneas mantiene el bloqueo de `Term` < 2 ms.
- [x] Web nueva con xlr8 1.7 conecta y funciona sin las funciones nuevas; web nueva con xlr8 1.8 las muestra.
- [ ] En un iPhone: tocar una entrada del historial la pone en el campo y no la ejecuta.
- [x] Los favoritos sobreviven a cerrar la app y desaparecen con **Forget this computer**.
- [x] Un bloque fallido muestra su código de salida y se puede copiar su salida.
- [x] El gesto cambia de sesión y no interfiere con el desplazamiento de la terminal.
- [x] A 1280 px hay barra lateral y no barra inferior; a 390 px, al revés.
- [x] El JS inicial de `/remote` sigue ≤ 60 KB gzip y el de la landing no crece.

**Cómo se verificó** (detalle en `docs/PERFORMANCE.md`):

- Rust: `fmt`, `clippy -D warnings`, `test` y `check --no-default-features`; mediciones contra v1.8.0.
- Web: la página compilada en Edge sin ventana contra un xlr8 **simulado**, con protocolos 1 y 2, a 390 px (táctil) y 1280 px. No se probó contra un xlr8 real a través de Tailscale.

**Sin verificar:**

- «En un iPhone…»: solo emulado. Falta un iPhone real y Tailscale (tampoco verificados en la SPEC 29).
- «Pedir el historial o una salida no produce redibujados»: revisado en el código (esos mensajes no piden redibujado en ninguna ventana), sin medición.

---

## Desviaciones aprobadas al implementar

- **Versiones:** v1.7.1 y v1.8.0 salieron antes. Los criterios que dicen «xlr8 1.7» y «1.8» se leen como servidor de protocolo 1 (1.7–1.8) y de protocolo 2 (1.9), y la línea base es v1.8.0.
- **`history.entries[].project`** es un booleano: la entrada se usó en el proyecto de la terminal abierta.
- **Escritorio:** el diseño pide 900 px **y** un puntero fino. Una tableta táctil ancha conserva la barra de teclas, sin la que no podría escribir. La barra lateral ya existía desde v1.7.x.
- **Barra de navegación en escritorio:** **Commands** y **Settings** quedan al pie de la barra lateral.
- **Salida con un programa a pantalla completa:** `output` contesta `error` (`full_screen`), porque la cuadrícula de los comandos está oculta.
- **Sin conexión**, la app muestra la pestaña Commands con los favoritos.
- **Revisión de seguridad:** la cola de mensajes de control quedó limitada también en bytes (8 MB), porque las respuestas de `output` podían acumularse en un cliente que no lee.

---

## Decisiones

**Confirmadas al aprobar la spec:**

- Favoritos en el teléfono, no en el PC: cero datos nuevos en xlr8 y sin adelantar el Panel de proyecto.
- Historial solo con control total.
- Tocar una entrada rellena el campo en vez de ejecutar.
- Salida de bloques en texto plano: menos peso que reproducir colores.
- Gestos solo en la barra de título.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| El historial contiene secretos escritos en comandos. | Solo control total, solo bajo petición, los comandos privados ya quedan fuera, y se documenta. |
| La SPEC 29 no está probada con hardware real y esta construye encima. | Verificarla antes de aprobar esta. |
| Salidas enormes bloquean el PTY. | Topes de líneas y bytes, y límite de tiempo del bloqueo de `Term`. |
