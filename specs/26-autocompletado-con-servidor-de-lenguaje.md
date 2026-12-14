# SPEC 26 — Autocompletado, imports y errores de tipos con servidor de lenguaje (TypeScript y JavaScript)

> **Estado:** Aprobado
> **Depende de:** SPEC 18 (editor con pestañas), SPEC 19 (diagnósticos y autocompletado local), SPEC 20 (rendimiento), SPEC 22 (editor)
> **Fecha:** 2026-12-14
> **Versión:** v1.4.0
> **Objetivo:** Que el editor complete con conocimiento de los tipos (miembros, imports y rutas), importe solo lo que se usa y marque errores de tipos en TypeScript y JavaScript, hablando con un servidor de lenguaje en un proceso aparte que solo existe mientras se editan esos archivos.

## Por qué existe esta spec

El autocompletado actual (SPEC 19) solo sugiere palabras que ya están en el archivo.
El usuario quiere saber qué datos trae una variable, completar imports y ver los errores de tipos al escribir.
SPEC 19 dejó el cliente LSP fuera a propósito, para una spec propia: es esta.

Prioridad de xlr8: la terminal no se entera.
El servidor es otro proceso, se habla con él desde sus propios hilos y no arranca hasta abrir un archivo suyo.
Sin archivos de código abiertos, xlr8 consume lo mismo que sin esta spec.

## Alcance

**Dentro:**

- **Cliente LSP propio y mínimo** (`src/lsp/`): JSON-RPC por `stdin`/`stdout`, con un hilo de lectura y otro de escritura por servidor.
  - `initialize`, sincronización incremental del documento (`didOpen`, `didChange`, `didClose`), `shutdown` y `exit`.
  - Peticiones canceladas con `$/cancelRequest` cuando el usuario sigue escribiendo; las respuestas de versiones viejas se descartan.

- **Servidor de TypeScript y JavaScript** (`.ts`, `.tsx`, `.js`, `.jsx`, `.mts`, `.cts`, `.mjs`, `.cjs`):
  - `typescript-language-server`, buscado en `node_modules/.bin` del proyecto y después en el `PATH`, igual que los linters de SPEC 19.
  - xlr8 no incluye ni descarga el servidor. Si falta, un aviso una sola vez dice cómo instalarlo y el editor sigue como hoy.
  - Un servidor por raíz de proyecto (`tsconfig.json`, `jsconfig.json` o `package.json`), compartido por sus pestañas.

- **Funciones en el editor:**
  - Completado semántico en el popup de SPEC 19: miembros tras `.`, identificadores, rutas y nombres exportados en `import`, con tipo y documentación corta.
  - Al aceptar algo que no está importado, se añade su `import`.
  - Errores y avisos de tipos en la bandeja Problems (SPEC 19), con subrayado.
  - Hover: al detener el puntero sobre un símbolo, su tipo y documentación.
  - Ir a la definición con `F12` o `Ctrl+clic`, abriendo otra pestaña si hace falta.

- **Ciclo de vida y consumo:**
  - El servidor arranca al abrir el primer archivo suyo y se cierra 60 s después de cerrar el último.
  - `code_editor.language_server.enabled` (activo por defecto) y un interruptor en Settings › Code Editor.
  - El pie del editor muestra el estado: arrancando, listo o no disponible.
  - Si el servidor muere, se reintenta una vez; después queda apagado hasta reabrir el archivo.

**Fuera de alcance (para specs futuras):**

- Otros lenguajes (`rust-analyzer`, `pyright`, `gopls`). El cliente se escribe sin nada específico de TypeScript para añadirlos después.
- Renombrar símbolos, buscar referencias, acciones de código, ayuda de firma, formateo por LSP y coloreado semántico.
- Astro, Vue, Svelte y MDX (necesitan sus propios servidores).
- Instalar o actualizar servidores desde xlr8.

## Modelo de datos

```rust
pub struct ServerKey {
    pub language: LanguageId, // TypeScript (JavaScript incluido)
    pub root: PathBuf,
}

pub enum ServerState {
    Starting,
    Ready,
    Unavailable(String),
}

pub struct CompletionEntry {
    pub label: String,
    pub detail: Option<String>,
    pub insert: String,
    /// Ediciones extra (el `import`).
    pub additional: Vec<TextEdit>,
}
```

Los diagnósticos usan `crate::lint::Diagnostic` con un origen nuevo.
Las posiciones LSP (UTF-16) se convierten a las columnas del editor en un solo sitio, con tests.
No se guarda nada entre sesiones salvo la configuración.

## Plan de implementación

1. **Prueba técnica.** Elegir entre `lsp-types` y tipos propios (MSRV 1.92, peso), y medir `typescript-language-server` en un proyecto pequeño y en uno grande: tiempo hasta listo, tiempo de completado y RAM. Anotar los números aquí antes de seguir.
2. **Transporte.** `src/lsp/{mod,transport,protocol}.rs`: procesos, encuadre `Content-Length`, hilos y cancelación. Tests con un servidor falso.
3. **Ciclo de vida.** Detección del servidor y de la raíz, arranque perezoso, apagado por inactividad, reintento, estado en el pie y configuración con su esquema.
4. **Sincronización y diagnósticos.** `didOpen`/`didChange`/`didClose` y errores de tipos en Problems.
5. **Completado.** Popup con resultados semánticos, mezclado con el local mientras el servidor no responde; auto-import.
6. **Hover e ir a la definición.**
7. **Documentación y cierre de `v1.4.0`.** `docs/editor.md`, `docs/configuration.md`, `docs/shortcuts.md`, `README.md`, `CHANGELOG.md`, licencias y medidas en `docs/PERFORMANCE.md`.

## Criterios de aceptación

- [ ] En un archivo `.ts`, escribir `.` tras un objeto tipado lista sus miembros con su tipo.
- [ ] Completar un nombre exportado por otro archivo o paquete añade su `import`.
- [ ] Dentro de las comillas de un `import` se completan rutas y paquetes.
- [ ] Un error de tipos aparece subrayado y en Problems, y desaparece al corregirlo, sin guardar.
- [ ] El hover muestra el tipo y `F12` abre la definición.
- [ ] Sin el servidor instalado, el editor funciona como antes y avisa una sola vez.
- [ ] Sin abrir archivos de TypeScript o JavaScript no se lanza ningún proceso; RAM en reposo y arranque no cambian más de un 5 %.
- [ ] La latencia de tecla a `present`, en terminal y en editor, no sube más de un 5 % con el servidor activo.
- [ ] Cerrar el último archivo termina el proceso a los 60 s; cerrar xlr8 no deja procesos vivos.
- [ ] fmt, clippy, tests y release pasan en Windows, Linux y macOS.

## Decisiones

- **Sí:** LSP en vez de ayuda propia por patrones. Saber qué datos trae una variable exige entender los tipos.
- **Sí:** proceso aparte, perezoso y desactivable. La RAM del servidor (cientos de MB en proyectos grandes) solo se paga al editar.
- **No:** incluir Node o el servidor dentro de xlr8. Dobla el tamaño y obliga a mantenerlo al día.
- **Sí:** empezar solo por TypeScript y JavaScript.
- **Definición rápida sin ronda de preguntas**, a petición del usuario. Revisar las preguntas abiertas antes de aprobar.

## Preguntas abiertas (resolver antes de aprobar)

1. ¿Hover e ir a la definición entran en la 1.4.0, o solo completado, imports y errores?
2. ¿Activado por defecto, o se enciende a mano la primera vez?
3. ¿Qué lenguaje va después: Rust o Python?

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| El servidor consume mucha RAM en proyectos grandes | Perezoso, con apagado por inactividad e interruptor; el consumo medido se documenta. |
| Ejecutar un binario de `node_modules` del proyecto es ejecutar código de ese proyecto | Mismo criterio que los linters de SPEC 19; en el paso 3 se decide si pedir confianza por carpeta. |
| Posiciones UTF-16 mal convertidas | Un único módulo de conversión con tests de emoji y caracteres anchos. |
| En Windows el servidor es un `.cmd` y quedan procesos huérfanos | Lanzarlo dentro de un *job object* y probarlo en los criterios. |
