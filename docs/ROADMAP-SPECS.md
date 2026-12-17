# Specs por crear

Prompts listos para pegar en `/spec`, en el orden recomendado. `/spec` asigna el número según lo que haya en `specs/` y deja la spec en `Borrador`; los números y versiones de abajo asumen que se crean en este orden. Si se cambia el orden, se intercambian.

| Orden | Spec | Versión | Esfuerzo | Estado |
| ----- | ---- | ------- | -------- | ------ |
| 28 | [Cliente de APIs](#28--cliente-de-apis) | v1.6.0 | Alto | Pendiente |
| 29 | [Remote: terminal desde el teléfono](#29--remote-terminal-desde-el-teléfono) | v1.7.0 | Alto | Pendiente |
| 30 | [Panel de proyecto](#30--panel-de-proyecto) | v1.8.0 | Medio | Pendiente |
| 31 | [Búsqueda, mosaico y utilidades](#31--búsqueda-mosaico-y-utilidades) | v1.9.0 | Medio | Pendiente |
| 32 | [Perfiles SSH](#32--perfiles-ssh) | v1.10.0 | Medio-alto | Pendiente |
| 33 | [Cliente SQL](#33--cliente-sql-opcional) (opcional) | v1.11.0 | Alto | Pendiente |

Todas las specs priorizan rendimiento, bajo consumo y optimización sin perder lo ya construido; cada prompt lo incluye como requisito.

La 28 va antes que la 30 porque la 30 reutiliza las `{{variables}}`. La 29 es independiente y puede adelantarse.

---

## 28 · Cliente de APIs

```text
/spec Cliente de APIs integrado, estilo Postman, para guardar y probar endpoints sin salir de xlr8.

Estructura: Proyectos → Carpetas (anidables) → Endpoints, más Entornos (local, staging, producción) por proyecto. Todo se guarda en JSON.

Funciona con cualquier URL, local o externa (APIs públicas, staging, producción): HTTPS con verificación de certificados, redirecciones configurables, proxy del sistema y opción por endpoint para aceptar certificados autofirmados con aviso visible.

Cada endpoint: método, URL, query params, path params, headers, body (JSON, form-data, urlencoded, texto, binario) y auth (Bearer, Basic, API key), heredable de proyecto o carpeta. El body JSON usa el editor de código existente, con validación y formato.

Variables: {{nombre}} en URL, params, headers, auth y body, resueltas por entorno activo, con autocompletado y aviso si falta alguna. Capturar un valor de una respuesta JSON a una variable (por ejemplo, login → {{token}}).

Respuesta: status, tiempo, tamaño, headers, body formateado con resaltado, plegado y búsqueda; historial de respuestas y diff entre dos con el visor de diff existente.

Importar y exportar: copiar como cURL, pegar un cURL para crear un endpoint, importar colecciones de Postman y OpenAPI. Los endpoints en localhost pueden usar el puerto detectado en las terminales.

Decisiones propuestas: los secretos van en el keyring del sistema, nunca en el JSON, para que exportar o commitear un proyecto no filtre tokens; almacenamiento en el directorio de datos por defecto, con opción de .xlr8/api/ dentro del repo para compartir con el equipo; las peticiones usan ureq en un hilo propio, sin bloquear la UI, con tiempo límite, cancelación y tope de tamaño de respuesta; sin coste de arranque ni memoria si no se abre.

Fuera de alcance: WebSocket, SSE, GraphQL, scripts pre/post, tests automatizados y sincronización en la nube.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```

## 29 · Remote: terminal desde el teléfono

> **Riesgo:** quien consiga acceso a esta función puede ejecutar cualquier comando en el PC. La spec debe tratar la seguridad como requisito, no como mejora posterior.

```text
/spec Remote: controlar las terminales de xlr8 desde el teléfono (o desde otro PC) con una web app instalable, pensada primero para móvil.

Qué se puede hacer: ver la lista de sesiones y grupos, abrir una terminal en vivo, escribir comandos, crear y cerrar sesiones, ver los bloques de comandos (estado, duración, salida), copiar y pegar, y cortar un proceso con Ctrl+C. Es la misma sesión que se ve en el PC, sincronizada en vivo.

Cliente: vive en website/ (Astro + Preact), en una ruta propia como /remote, separado de la landing y la documentación. PWA instalable en iPhone (añadir a pantalla de inicio): pantalla completa, safe areas, icono y splash. Móvil primero, con aspecto de app: barra de navegación abajo (Sesiones, Terminal, Comandos, Ajustes), barra de teclas sobre el teclado (Esc, Tab, Ctrl, Alt, flechas, Ctrl+C, |, /, ~), campo de entrada cómodo para comandos largos, historial y comandos guardados a un toque, gestos para cambiar de sesión, tamaño de fuente ajustable y vertical/horizontal. En PC se adapta con barra lateral y teclado físico. Terminal renderizada con xterm.js. Sigue el tema de xlr8.

Servidor: dentro de xlr8, apagado por defecto, se activa en Settings. WebSocket en hilos propios, sin bloquear la UI y sin coste cuando está apagado. Definir qué tamaño de terminal (columnas y filas) manda cuando el teléfono y el PC miran la misma sesión.

Seguridad: emparejamiento con código QR, clave por dispositivo, tráfico cifrado, lista de dispositivos con revocación, límite de intentos, indicador visible en xlr8 cuando hay alguien conectado, opción de solo lectura y botón para cortar todo. Nunca escuchar en internet sin cifrado.

Conexión (a decidir en las preguntas): una web servida por HTTPS no puede abrir ws:// a un PC, hace falta wss://. Recomendación para la primera versión: red privada con Tailscale (tailscale serve da HTTPS y certificado), sin servidor propio. Alternativas: túnel de Cloudflare, o un relay propio con cifrado de extremo a extremo (más cómodo, pero hay que alojarlo y mantenerlo).

Actualizar la política de privacidad del README, que hoy dice que el único tráfico saliente es OpenRouter.

Fuera de alcance: notificaciones push, editor de archivos, git, navegador, transferencia de archivos, encender el PC en remoto y varios usuarios.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```

## 30 · Panel de proyecto

Junta comandos guardados, tareas, puertos y `.env`: todos dependen de la carpeta de la terminal enfocada.

```text
/spec Panel de proyecto en el panel de herramientas, según la carpeta de la terminal enfocada, con cuatro secciones.

1. Comandos guardados: globales y por proyecto, con nombre, descripción y {{variables}} que se piden al ejecutar (mismo motor que el cliente de APIs); accesibles desde la paleta.
2. Tareas: scripts de package.json, targets de cargo, make y just; ejecutar, parar y reiniciar con un clic en una terminal nueva o existente.
3. Puertos y procesos: puertos en escucha, qué proceso y sesión los usa, abrir en el navegador integrado y matar el proceso con confirmación.
4. Entorno: ver los archivos .env con valores ocultos por defecto, comparar con .env.example, avisar de claves que faltan y usar sus valores como variables en comandos y endpoints.

Todo el escaneo va fuera del hilo de UI, y en Windows, Linux y macOS.

Fuera de alcance: Docker, variables del sistema operativo y ejecución programada de tareas.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```

## 31 · Búsqueda, mosaico y utilidades

```text
/spec Productividad del espacio de trabajo: búsqueda en todo el proyecto, mosaico manual y utilidades para desarrollo.

1. Búsqueda de texto en todo el proyecto (respeta .gitignore, con regex, mayúsculas, palabra completa, filtros de inclusión y exclusión), resultados en streaming que abren el archivo en la línea, y reemplazo con vista previa.
2. Splits manuales horizontales y verticales dentro del mosaico, guardando tamaños en session.json.
3. Arrastrar archivos del árbol a la terminal para pegar la ruta escapada según el shell.
4. Utilidades desde la paleta, sobre texto seleccionado o pegado: decodificar JWT, base64, URL encode, timestamp, UUID, hash, formatear JSON y probar regex. Todo local.

Fuera de alcance: índice persistente del proyecto y refactorizaciones semánticas.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```

## 32 · Perfiles SSH

```text
/spec Perfiles SSH: guardar hosts y conectarse desde xlr8 como un perfil más.

Hosts con nombre, usuario, puerto, clave y carpeta inicial; importar ~/.ssh/config; abrir desde el menú de perfiles y la paleta; usar el ssh del sistema (sin cliente propio). Integración de shell en el host remoto (bloques, cwd, estado) sin modificar sus dotfiles, y gestión de reenvío de puertos. Contraseñas y passphrases nunca en JSON: ssh-agent o keyring del sistema.

Fuera de alcance: SFTP, explorador de archivos remoto y editor remoto.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```

## 33 · Cliente SQL (opcional)

Antes de crearla, medir cuánto suma al binario (33,6 MB) y a la memoria en reposo (~250 MB).

```text
/spec Cliente SQL mínimo para SQLite y PostgreSQL: conexiones guardadas (contraseña en el keyring), árbol de tablas y columnas, editor SQL con resaltado, resultados en tabla virtualizada con exportación a CSV y JSON, historial de consultas, y modo solo lectura por defecto en conexiones marcadas como producción. Sin coste de arranque ni memoria si no se usa; feature de Cargo desactivable.

Fuera de alcance: otros motores, diseñador de esquemas, migraciones y edición de celdas.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```
