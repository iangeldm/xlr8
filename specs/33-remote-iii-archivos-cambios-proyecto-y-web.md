# SPEC 33 — Remote III: administrar el PC desde el teléfono

> **Estado:** Implementado (aprobada por instrucción del autor, 2026-12-19)
> **Depende de:** SPEC 29 y 30 (Remote), SPEC 17 (control de versiones), SPEC 32 (panel de proyecto)
> **Fecha:** 2026-12-19
> **Versión:** v1.9.0 (publicada junto con la SPEC 30)
> **Objetivo:** Poder salir de casa y administrar el trabajo desde el teléfono: saber qué corre en cada terminal, leer y copiar su salida con naturalidad, ver y descargar archivos, revisar los cambios, lanzar lo del proyecto y abrir el servidor que se está desarrollando.

---

## Reglas

- **Rendimiento:** con Remote apagado el coste no cambia. Sin pedirlo desde el teléfono no se lee ni se envía nada. El disco y git nunca se tocan en el hilo de UI.
- **Solo lectura de archivos y git.** Desde el teléfono no se escribe, borra, renombra ni se hace commit.
- **Solo control total** para Files, Changes, Project y Web. Un dispositivo `read_only` sigue viendo terminales y bloques.
- **Confinado a la raíz:** Files y Changes solo ven la raíz del proyecto de una terminal abierta (o su carpeta si no hay proyecto). Las rutas se canonizan; un enlace que sale de la raíz se rechaza.

---

## Alcance

### A. Identificar lo que corre

1. Cada sesión muestra el mismo logo que en el PC (agy, cargo, npm, pnpm, opencode, claude, codex, git…), detectado por xlr8 y enviado como `brand`. Con un PC anterior la web detecta por su cuenta.

### B. Desplazar y seleccionar en la terminal

2. Deslizar en vertical recorre el historial con inercia. En un programa a pantalla completa (o con ratón activado) el gesto llega al programa como la rueda del PC.
3. Pulsación larga selecciona **sobre la propia terminal**, con sus colores: sin cambiar de pantalla ni congelarla. Dos asas ajustan la selección y una barra ofrece **Copy**.

### C. Navegación

4. Teléfono, barra inferior: **Terminal**, **Files**, **Changes**, **Web**, **Project**. Las sesiones se abren desde el título y los ajustes desde la cabecera.
5. PC (≥ 900 px y ratón): sesiones a la izquierda y esas cinco vistas como pestañas sobre el área principal.

### D. Files

6. Árbol de la raíz por carpetas, con iconos por tipo.
7. Código y texto con números de línea; Markdown renderizado (y su fuente); imágenes; vídeo, audio y PDF.
8. **Descargar** cualquier archivo, hasta 200 MB, con progreso y cancelación.

### E. Changes

9. Archivos cambiados (preparados, sin preparar y nuevos) con su diff unificado.
10. Grafo de los últimos 200 commits con ramas y etiquetas; al abrir uno, sus archivos y su diff.

### F. Project

11. Comandos guardados y tareas del proyecto: tocar uno lo lleva al campo de comandos (con sus `{{variables}}`); nada se ejecuta sin **Send**.
12. Historial y favoritos (la antigua pestaña Commands).
13. Variables que faltan en `.env` respecto a su ejemplo: solo los nombres.

### G. Web

14. Lista de los puertos que escuchan las terminales de xlr8.
15. **Open** publica ese puerto en la tailnet con Tailscale Serve y lo abre en el navegador del teléfono. **Stop sharing** lo retira.
16. Ajuste **Settings › Remote › Share local servers**, apagado por defecto: sin él el teléfono solo ve la lista.
17. xlr8 nunca usa Funnel, nunca pisa una ruta existente y retira las suyas al apagar Remote o el ajuste, y al arrancar las que quedaron.
18. **Kill process** con confirmación.

### Fuera de alcance

- Editar, subir o borrar archivos; acciones de git.
- Ver o controlar el navegador integrado del PC (reflejo de pantalla).
- El cliente de APIs (SPEC 28) en el teléfono.
- Valores de `.env`.

---

## Protocolo 3

xlr8 1.9 acepta clientes 1–3. La web acepta servidores 1–3 y solo ofrece lo que el servidor entiende.

| Dirección | Mensajes |
| --- | --- |
| Cliente → servidor | `scroll`, `list`, `read`, `changes`, `diff`, `log`, `commit`, `project`, `ports`, `share`, `unshare`, `kill` |
| Servidor → cliente | `dir`, `file`, `changes`, `diff`, `log`, `commit`, `project`, `ports`, `shared` |

- `sessions[].brand` es opcional.
- Los archivos viajan en trozos de 256 KB (frame binario de tipo `2`: `seq`, desplazamiento, datos), pedidos uno a uno por el cliente, así la cola nunca crece.
- Las rutas son relativas a la raíz y usan `/`.

---

## Plan de implementación (un commit por paso)

1. Logos de lo que corre.
2. Desplazamiento y selección en la terminal.
3. Navegación nueva.
4. Files.
5. Changes y grafo.
6. Project.
7. Web.
8. Revisión de seguridad, mediciones, documentación (en y es) y versión.

---

## Criterios de aceptación

- [x] `pnpm`, `npm`, `cargo`, `opencode`, `claude` y `codex` muestran en el teléfono el mismo logo que en el PC.
- [x] Deslizar recorre el historial; en `less` o `vim` mueve el programa.
- [x] Seleccionar y copiar no cambia de pantalla ni detiene la salida.
- [ ] Files abre código, Markdown, imagen, vídeo y PDF, y descarga un archivo idéntico (mismo hash).
- [x] Una ruta con `..` o un enlace fuera de la raíz recibe `error`.
- [x] Changes muestra el diff de un archivo modificado y el grafo, sin modificar el repositorio.
- [x] Un `read_only` que pide cualquiera de los mensajes nuevos salvo `scroll` recibe `error`.
- [ ] Compartir un puerto abre la página en el teléfono; apagar Remote retira la ruta.
- [x] Todo lo anterior funciona a 390 px (táctil) y 1280 px (ratón).
- [x] Con Remote apagado, `--bench perf` y `--bench` en los márgenes de la SPEC 30.
- [x] El JS inicial de `/remote` sigue ≤ 60 KB gzip.

**Cómo se verificó:** `fmt`, `clippy -D warnings`, `test` y `check --no-default-features`; la web compilada en Edge sin ventana contra un xlr8 **simulado**, a 390 px (táctil) y 1280 px. JS inicial: 23,2 KB.

**Sin verificar:**

- Nada se probó contra un xlr8 real a través de Tailscale ni en un iPhone o Android real.
- Vídeo, audio y PDF no se abrieron en la prueba (imagen, Markdown, código y descarga sí).
- Compartir un puerto y retirar la ruta: probado con un Tailscale falso, no con uno real.

---

## Desviaciones al implementar

- **Web:** primero **Share** y luego **Open**, porque un navegador no deja abrir una pestaña después de esperar la respuesta.
- **Project:** el historial y los favoritos quedan en **Project › History**; la antigua pestaña Commands desaparece.
- **Solo lectura:** el desplazamiento del historial es local; `scroll` no se envía.
- **PC anterior (protocolo < 3):** en pantalla completa el gesto envía flechas, como hasta ahora.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Un teléfono robado lee archivos (incluidos secretos). | Solo control total (que ya podía leerlos con la terminal), bloqueo con Face ID, revocación. |
| Un puerto compartido queda accesible a toda la tailnet sin autenticación. | Apagado por defecto, solo puertos de terminales de xlr8, rutas retiradas al apagar. |
| Vite y otros servidores rechazan el host `*.ts.net`. | Documentar `server.allowedHosts`. |
| `scroll` en un dispositivo de solo lectura. | En solo lectura solo recorre el historial local; el mensaje no se envía. |
