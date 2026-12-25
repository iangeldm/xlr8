# Registro de cambios sin spec

Cambios publicados por decisión directa del equipo, fuera del flujo de specs.
Cada entrada dice qué se hizo y por qué no tuvo spec.

## Sin publicar — Emojis en el editor de código (2026-12-24)

El hallazgo 83 de la [SPEC 41](41-hallazgos.md), que se dejó sin corregir porque cambia lo que se ve. El usuario pidió corregirlo al ver una captura.

- Un emoji o un carácter chino, japonés o coreano ocupa dos columnas en el editor y en los diffs. Todo cuenta con `src/files/columns.rs`: el dibujo, el cursor, los clics y el ajuste de línea.
- Las flechas, `Backspace` y `Supr` tratan como uno solo un emoji hecho de varios.
- `unicode-segmentation` y `unicode-width` pasan a dependencias directas; ya se compilaban.

## v1.15.2 — Codificación y secretos (2026-12-24)

Dos decisiones que dejó abiertas la [SPEC 41](41-revision-de-codigo.md), tomadas por el usuario al cerrarla.

- **Latin-1 y Windows-1252:** el archivo se abre y se guarda en su codificación. Se elige cuando no tiene marca de orden y sus bytes no son UTF-8 válido, salvo que haya más caracteres UTF-8 correctos que bytes dañados. Si se escribe algo que no cabe, el archivo pasa a UTF-8 y un aviso lo dice.
- **Mensajes de commit con IA:** a los nombres de la SPEC 17 se suman `*.env` y `.dev.vars*`, que van solo por nombre.

## v0.19.0 — Ventanas propias y correcciones de UI (2026-12-09)

Decisión directa del equipo: una release minor con fallos y detalles vistos al usar la app, y las ventanas propias pedidas en la misma lista. No tuvo spec porque nació como lista de fallos; la parte de ventanas propias se aceptó hacer en esta versión sabiendo que es del tamaño de una spec.

- **Fallos:** la X de Configuración cerraba la app (la zona del botón cerrar ventana bajaba hasta el contenido del terminal); el hover se quedaba en la fila anterior al moverse la lista bajo el puntero; el navegador se recargaba al abrir terminales o cambiar el layout (el repintado de ConPTY tras un resize parecía un reinicio del servidor); los bordes de los paneles laterales no se podían arrastrar cuando una barra de scroll compartía el borde.
- **Cambios:** zoom por defecto un paso más cerca (`font.size` 17, `ui_scale` 1.05; ese es el nuevo zoom 0); Configuración ocupa el sitio de los terminales como Stats, con el contenido centrado; botón `✦` de IA más grande; «Open in editor» con icono de lápiz; tooltips de filas junto al puntero.
- **Ventanas propias:** terminales, ventanas de archivo y diff y el panel de herramientas pasan a una ventana del sistema y vuelven con su botón, su X o arrastrándolos a la zona «Drop here to dock» de la ventana principal. Cada ventana tiene su superficie y su renderer; el resto del estado es compartido y sus eventos y frames corren el código de la ventana principal con el contexto de la ventana intercambiado (`src/app/detach_ui.rs`).
- **Decisiones:** la ventana principal conserva al menos una ventana; el navegador no sale de la principal (su WebView es hija de esa ventana); las ventanas propias no se guardan en la sesión; la paleta, Configuración, Stats y los menús de sesión se abren en la principal.

Releases anteriores que pasaron por aquí y ya tienen su spec:

- v0.16.0 — Rediseño visual → [SPEC 15](15-rediseno-visual-paneles-laterales-y-stats.md).
- v0.17.0 — Mosaico de terminales, panel de herramientas y gestión de sesiones → [SPEC 16](16-mosaico-grupos-y-panel-de-herramientas.md).
