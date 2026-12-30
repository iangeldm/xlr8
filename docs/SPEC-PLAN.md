# Specs por crear

Prompts listos para pegar en `/spec`, en orden. `/spec` asigna el número según lo que haya en `specs/`; los números y versiones de abajo asumen este orden. El detalle de cada punto está en [`ROADMAP.md`](ROADMAP.md).

| Spec | Tema | Versión | Estado |
| ---- | ---- | ------- | ------ |
| 38 | [Fixes pendientes](#38--fixes-pendientes) | v1.13.1 | Implementado |
| 39 | [Mejoras de interfaz y de funciones](#39--mejoras-de-interfaz-y-de-funciones) | v1.14.0 | Implementado |
| 40 | [Editor inteligente y edición en los diffs](#40--editor-inteligente-y-edición-en-los-diffs) | v1.15.0 | Implementado |
| 41 | [Revisión de código](#41--revisión-de-código) | v1.15.1 | Implementado |
| 42 | [Extensiones](#42--extensiones) | v1.16.0 | Implementado |
| [43](../specs/43-optimizacion-de-consumo-y-source-control.md) | [Optimización de consumo y rendimiento](#43--optimización-de-consumo-y-rendimiento) | v1.16.1 | Implementado |
| [44](../specs/44-rediseno-web-y-benchmarks.md) | [Rediseño web y benchmarks](#44--rediseño-web-y-benchmarks) | Web v0.6.0 | Implementado |
| 45 | [Auditoría de seguridad](#45--auditoría-de-seguridad) | v1.16.2 | Pendiente |

## 38 · Fixes pendientes

```text
/spec Fixes pendientes (v1.13.1): resolver todos los de la sección 38 de docs/ROADMAP.md.

Cada fix parte de la causa, no del síntoma: los tests intermitentes se arreglan esperando a la condición real, sin subir tiempos a ciegas ni desactivarlos. Separar lo que se puede verificar en Windows y en CI de lo que necesita probarse a mano en Linux o macOS, y no dar esto último por hecho sin la prueba.

Fuera de alcance: funciones nuevas y cambios de diseño.
```

## 39 · Mejoras de interfaz y de funciones

```text
/spec Mejoras de interfaz y de funciones (v1.14.0): todos los puntos de la sección 39 de docs/ROADMAP.md más las mejoras de interfaz, terminal y navegador listadas abajo, en una sola spec.

- OpenRouter: la lista de modelos ofrece variantes :batch, que fallan con un error 404 porque no funcionan con chat/completions. No ofrecer modelos incompatibles, tampoco desde la caché ya guardada, y avisar con un mensaje claro si el modelo configurado es una de ellas.
- SQL: iconos del tamaño del resto de paneles.
- Terminal (scroll): al subir con el scroll, la vista se queda donde la deja el usuario, también con output llegando. Reproducir y encontrar la causa antes de corregir, y cubrirlo con un test.
- Terminal (input visible al escribir): cuando se escribe en el input normal de la terminal y el texto se acerca o supera el borde de la pestaña/panel, ajustar automáticamente el desplazamiento horizontal/vista siguiendo el cursor en tiempo real (al escribir, pegar, borrar o mover el caret) para que el texto que se está escribiendo y el cursor se mantengan siempre visibles en lugar de quedar ocultos fuera del borde. Reproducir la causa y cubrir con test.
- Terminal (autocierre de comillas en el input): al escribir " o ' en el input de la terminal, insertar automáticamente la comilla de cierre dejando el cursor en medio ("|" / '|'). Saltar sobre la comilla de cierre si el usuario vuelve a escribirla, envolver si hay texto seleccionado y evitar falsos positivos (tras escape \ o en contracciones pegadas a letras como don't). Si el usuario no la quería, borrar la primera o la última comilla (con Backspace o Delete) debe funcionar limpiamente sin bloquear ni dejar caracteres sobrantes. Cubrir con tests.
- Source Control (fuente del mensaje de commit): igualar el tamaño de fuente del texto escrito en el cuadro de mensaje de commit (src/ui/scm/message.rs) al mismo tamaño del placeholder (CAPTION), eliminando la fuente excesivamente grande actual y manteniendo ajuste de línea, selección, posición del caret y crecimiento dinámico de 3 a 10 líneas.
- Sidebar (estados vacíos centrados): centrar verticalmente en el eje Y los mensajes de estado vacío de todas las pestañas del sidebar (por ejemplo «Working tree clean / Nothing changed since the last commit.» en Source Control y los equivalentes en Files, Search, SQL, API, Project y navegador en reposo) dentro del área útil debajo de la cabecera/controles, para que no se confundan con la interfaz superior.
- Navegador integrado (botón cerrar y volver a reposo): añadir un botón explícito en la barra del panel de navegador para cerrar/descargar la página web activa cuando ya no se necesite, destruyendo el WebView y deteniendo Live Preview si estaba activo para liberar completamente su consumo de memoria, CPU y GPU, y devolviendo el panel a su estado inicial en reposo hasta que se abra o introduzca otro enlace.
- Files: mejorar el cambio entre Tree y Search. Los atajos no cambian: Ctrl+Alt+F sigue abriendo la búsqueda en el proyecto.
- Stats: rediseño con identidad propia, más atractivo y menos genérico, con toda la IA (hoy AI usage, Models y Tasks) en una sola sección bien organizada y sin perder datos.
- Barra de estado: al hacer clic en el directorio actual, abajo, no abre. Reproducir, corregir y permitir elegir gestor de archivos o editor.
- Abrir en editor: detectar Antigravity IDE, que se instala en Programs\Antigravity IDE\bin\antigravity-ide.cmd y src/files/editors.rs busca en otra ruta.
- Diseño de los editores: el icono de cada uno es su logo oficial, bien adaptado: mismo tamaño y peso visual que los demás iconos, nítido a cualquier escala y legible en temas claros y oscuros. Icono genérico solo si no hay logo.
- Menú contextual de Files: evitar las dos franjas rojas seguidas de «Move to Trash» y «Delete Permanently», conservando las dos acciones y la confirmación del borrado permanente.

Requisito: sin perder funciones ni empeorar --bench perf ni --bench typing.
```

## 40 · Editor inteligente y edición en los diffs

```text
/spec Editor inteligente y edición en los diffs (v1.15.0): elevar las ayudas de código del editor (Files y diffs) al nivel de experiencia de VS Code y permitir editar el archivo directamente en la ventana de diff.

Parte 1 · Mejoras del editor de código (compartidas entre Files y diffs editables):
- Soporte completo para .astro, .tsx, .jsx y archivos tipados: conseguir paridad real con .ts en diagnósticos en vivo, inferencia y hover de tipos (Ctrl+Shift+I), autocompletado semántico, resolución de imports y aliases de tsconfig.json/jsconfig.json, ir a definición (F12), signature help y Quick Fixes (Ctrl+.). Diagnosticar y corregir por qué hoy no llegan los tipados ni los imports en .astro y .tsx/.jsx (revisar languageId, resolución de typescript.tsdk, raíz de workspace, sincronización LSP de astro-ls y typescript-language-server/vtsls, soporte de frontmatter, Astro.props, expresiones {...}, props de componentes, <script> y <style> en .astro, y aviso claro para instalar el servidor si falta).
- Autocompletado de marcado para .html, .astro, .tsx, .jsx (y .htm/.mdx):
  - Atributos conscientes del dialecto: atributos HTML estándar y directivas de Astro (class:list, set:html, client:*, transition:*) en .html/.astro frente a props DOM/React en camelCase (className, htmlFor, tabIndex, readOnly, defaultValue, aria-*, data-*, etc.) en .tsx/.jsx, junto con valores enumerados frecuentes.
  - Eventos por lenguaje: sugerencia de manejadores de eventos propios de cada dialecto (onclick/oninput en HTML vs onClick/onChange/onSubmit/onKeyDown con su tipado en .tsx/.jsx).
  - Etiquetas y autocierre: al escribir una etiqueta (p. ej. h1 + aceptar/Tab o al escribir <h1>) insertar apertura y cierre (<h1>|</h1>) con el cursor en medio; respetar elementos vacíos/void (<img>, <br>, <input>, <meta>, <link>, <hr>, etc.) y etiquetas autocerradas (<Comp />).
  - React Fragment: en .tsx/.jsx, al escribir <> autocerrar automáticamente con </> dejando el cursor dentro (<>|</>), sin interferir con operadores de comparación ni genéricos de TypeScript (Array<T>).
- Auto-imports al escribir y con Ctrl+Space:
  - Al escribir el nombre de una función, variable, constante, tipo o componente del proyecto o de dependencias aún no importado, ofrecerlo en el popup indicando la ruta/módulo de origen y, al aceptarlo, insertar el símbolo y añadir (o fusionar en un import existente) la sentencia import de forma atómica en un solo paso de deshacer (Ctrl+Z).
  - Al entrar o editar un archivo con símbolos sin definir/importar, pulsar Ctrl+Space con el cursor al inicio, dentro o al final de la palabra debe mostrar la(s) opción(es) de autoimportar ese símbolo (vía completionItem/resolve + additionalTextEdits y codeAction de auto-import del LSP, más respaldo ligero si aplica), priorizando rutas locales/alias del proyecto y sin duplicar imports.
- Snippet dinámico lorem / lorem<N>: en cualquier archivo editable de código, escribir lorem y aceptar inserta un texto de Lorem Ipsum medio corto (~30 palabras, como en VS Code); escribir lorem<N> (p. ej. lorem50, lorem10, cualquier entero positivo razonable) genera e inserta exactamente N palabras de Lorem Ipsum. Mostrarlo en el popup con previsualización y aplicarlo como un único paso de deshacer.
- Previsualización y selector interactivo de colores:
  - Detectar colores en todos los archivos editables compatibles y dibujar un recuadro (swatch) con el color real (con patrón de transparencia cuando aplique) en línea junto al valor.
  - En .css (y .scss, .pcss, .postcss y bloques <style> de .astro/.html): soporte detallado para #rgb, #rgba, #rrggbb, #rrggbbaa, rgb()/rgba() (sintaxis clásica y moderna con espacios y /), hsl()/hsla(), hwb(), oklch(), oklab(), lab(), lch(), color(...), colores nombrados estándar de CSS en propiedades de color y resolución de variables CSS (var(--...)) definidas en el documento.
  - En JS, TS, JSX, TSX, Astro, JSON, HTML, SVG, TOML, YAML y otros lenguajes: detectar literales de color válidos (evitando falsos positivos) colocando el recuadro siempre justo al inicio del código de color (ej. "[■]#fff").
  - Al hacer hover sobre el recuadro o el valor del color, mostrar una paleta interactiva (estilo VS Code) para cambiar tono, saturación/brillo y opacidad/alpha, y alternar el formato del código (HEX ↔ RGB/RGBA ↔ HSL/HSLA ↔ OKLCH según contexto), actualizando el texto en vivo en un solo paso de deshacer y preservando comillas/delimitadores. Combinar LSP (documentColor/colorPresentation) con detección local rápida sin coste en reposo.

Parte 2 · Edición en los diffs:
El lado nuevo se edita con el mismo editor de Files, sin duplicarlo: lint y diagnósticos, ayuda de tipos, autocompletado, auto-imports, snippets (incluido lorem/loremN), colores inline con paleta, ir a la definición, deshacer y guardado atómico. En vista lado a lado y en línea. El lado antiguo es de solo lectura.

El diff se recalcula mientras se escribe, fuera del hilo de UI, sin mover el cursor ni el scroll. Si el archivo también está abierto en Files, los dos comparten contenido, cambios sin guardar e historial de deshacer.

Definir qué diffs se editan: los que comparan con el archivo del disco sí; los de staged, commits y stash son de solo lectura, con un botón para abrir el archivo. Stage y Discard por hunk siguen funcionando: decidir qué hacen con cambios sin guardar. Cubrir archivos borrados, en conflicto, binarios, demasiado grandes o modificados fuera de xlr8.

Los valores de un .env siguen el mismo criterio que en el editor.

Fuera de alcance: editor de conflictos de 3 vías y stage por línea.

Aceptación: latencia de tecla en Files y en el diff dentro del límite del editor, 0 % CPU en reposo, tests de cada ayuda del editor (.astro/.tsx/.jsx, HTML/Fragment, auto-imports, loremN, colores CSS/JS/TS) y sin empeorar --bench files ni --bench perf.
```

## 41 · Revisión de código

```text
/spec Revisión de código completa (v1.15.1): inspeccionar todo src/ para simplificar, quitar código muerto o duplicado y corregir errores, sin cambiar funciones, diseño ni experiencia de uso.

Trabajar por módulos, en pasos pequeños que compilen y pasen los tests, empezando por los archivos más grandes (src/app.rs tiene casi 12.000 líneas). Registrar cada hallazgo como simplificación, código muerto o error. Antes de refactorizar algo sin tests, añadir los que fijen su comportamiento actual. Revisar también dependencias y features de Cargo sin uso, unwrap() que puedan fallar en ejecución y trabajo bloqueante en el hilo de UI.

Las mejoras de velocidad entran si son seguras y se miden; la investigación de consumo es de la SPEC 43.

Fuera de alcance: funciones nuevas, rediseños y cambios de formato en los archivos del usuario.

Aceptación: fmt, clippy y tests en los tres sistemas, comparación visual de las pantallas principales y --bench perf sin empeorar.
```

## 42 · Extensiones

```text
/spec Extensiones (v1.16.0): una vista para activar y desactivar las funciones opcionales de xlr8, de modo que desactivarlas mejore el rendimiento.

Todas las funciones vienen incluidas en el programa: sin descargas, tienda ni código de terceros.

Vista: icono en la barra superior y modal como Configuración, Remote o Stats, al estilo de las extensiones de VS Code. Buscar, ver qué hace cada una, su estado y lo que consume, y activarla o desactivarla sin reiniciar cuando sea posible.

Siempre activas: terminal, Files, Changes con control de versiones y Project. Opcionales: cliente de APIs, SQL, navegador, Remote y las que proponga la spec (servidores de lenguaje, linters, utilidades, SSH, IA…). Proponer la lista completa, con lo que ahorra cada una y las dependencias entre ellas.

Al activar una, aparece automáticamente donde le toca. Desactivada, no aparece en el sidebar, los menús, la paleta, los atajos ni Configuración, y no tiene hilos, procesos, temporizadores, memoria ni recursos de GPU. Desactivar con trabajo abierto (consultas, conexiones, cambios sin guardar) avisa antes y lo cierra bien. Los datos y la configuración se conservan.

Una instalación nueva trae activo solo lo básico. Quien actualice conserva activo lo que usaba.

Fuera de alcance: descargar extensiones, extensiones de terceros y reducir el tamaño del binario.

Aceptación: por cada extensión, memoria, hilos, CPU y arranque medidos activada y desactivada, sin consumo propio cuando está desactivada, y activar y desactivar varias veces sin que crezca la memoria.
```

## 43 · Optimización de consumo y rendimiento

```text
/spec Optimización de consumo y rendimiento (v1.16.1): bajar el uso de GPU, CPU y memoria, y acelerar drásticamente el sistema de Source Control, sin perder funciones, diseño ni experiencia de uso.

Problema 1 · Consumo de recursos: al hacer clic en algunas cosas o usar ciertas funciones, la GPU llega al 20 % y el procesador al 10 %. Primero medir e identificar qué acciones lo provocan y por qué (redibujados completos, animaciones, reconstrucción de texto, subidas a la GPU, hilos que despiertan sin motivo); después corregir por orden de impacto. Ninguna optimización sin medición antes y después.

Problema 2 · Lentitud en Source Control: acciones como stage/unstage (individual, múltiple y por hunk), discard, commit, amend, push, pull, sync y refresco de estado/grafo se sienten muy lentas frente a VS Code. Perfilar cada operación en src/scm/ y src/ui/scm/, eliminar llamadas a git redundantes o encadenadas en serie, evitar recargas completas del estado/diff/grafo tras cambios acotados y aplicar actualizaciones optimistas (optimistic UI) donde la latencia real de git sea inevitable (reflejando al instante en la interfaz movimientos de stage/unstage, discard o commit, reconciliando en segundo plano al terminar git y haciendo rollback limpio con aviso claro si falla). Mantener cero trabajo bloqueante en el hilo de UI.

Incluir lo pendiente de la sección 43 de docs/ROADMAP.md: memoria en reposo, redibujado parcial de la UI, memoria que no se devuelve al cerrar paneles (incluidos SQL, SSH y navegador en reposo), tamaño del binario y mediciones sin hacer.

Medir con las extensiones de la SPEC 42 activadas y desactivadas. Añadir a --bench escenarios que reproduzcan los picos por interacción y la latencia de acciones de Source Control, para que no vuelvan. Repetir las mediciones con la máquina libre y publicar los resultados en docs/PERFORMANCE.md.

Aceptación: límites concretos de GPU y CPU por interacción, latencia percibida de Source Control comparable a VS Code con tests de rollback optimista, cero redibujados en reposo, y latencia de tecla y throughput sin empeorar.
```

## 44 · Rediseño web y benchmarks

```text
/spec Rediseño web y benchmarks (website/): actualizar la web pública de xlr8 para alinearla visualmente con la aplicación actual e incorporar benchmarks comparativos reales frente a las terminales más populares y VS Code.

- Hero adaptado a la UI actual: rediseñar el hero (HeroSection.astro, TerminalDemo.tsx y terminal-demo/*) para reflejar fielmente la interfaz actual de xlr8 (chrome, barra superior y de estado, paneles laterales/herramientas, bloques, editor, diffs y novedades hasta la SPEC 43), manteniendo la demostración interactiva.
- Diseño general alineado con la aplicación: actualizar la paleta, superficies, bordes, controles, tarjetas y jerarquía visual de toda la web (landing, blog y documentación en website/) para que correspondan al estilo actual de la UI de xlr8 (hoy anclado a tokens de v0.16), manteniendo las mismas fuentes tipográficas actuales (Geist, Geist Mono y Geist Pixel).
- Benchmarks comparativos: añadir una sección destacada de benchmarks (actualizando SpeedSection.astro y docs/PERFORMANCE.md) comparando xlr8 frente a terminales modernas populares parecidas a Warp (como Warp, Ghostty, Alacritty, WezTerm, Kitty y Windows Terminal) y frente a VS Code. Cubrir métricas clave de velocidad, rendimiento y consumo basadas en las mediciones optimizadas de la SPEC 43: arranque/primer frame, latencia de tecla a pantalla, throughput (100 MB / p99 por frame), memoria en reposo y bajo carga, CPU/GPU, tamaño del binario y trabajo con archivos/repos grandes. Documentar hardware, versiones, fecha y metodología reproducible con transparencia.
- Mantener paridad completa en inglés y español (en/es), diseño responsive, rendimiento web y accesibilidad.

Fuera de alcance: cambios en el binario de Rust o nuevas funciones dentro de la app de escritorio.

Aceptación: build y lint de website/ limpios, comparación visual desktop/móvil en en y es, fuentes Geist conservadas y todos los números de benchmarks respaldados por mediciones reproducibles.
```

## 45 · Auditoría de seguridad

La skill es [`cloudflare/security-audit-skill`](https://github.com/cloudflare/security-audit-skill). Se instala en el proyecto y la spec se trabaja con ella; la skill es gratuita. Leer su `SKILL.md` antes de usarla.

```text
/spec Auditoría de seguridad de todo el proyecto (v1.16.2) con la skill security-audit de Cloudflare (github.com/cloudflare/security-audit-skill), y corrección de lo que encuentre.

Alcance: la aplicación, la web app de website/ (incluido el rediseño de la SPEC 44), los workflows de CI y las dependencias. Prioridad:
- Remote: emparejamiento, autenticación, cifrado, permisos, revocación y exposición en la red. Quien entre puede ejecutar comandos en el PC.
- Actualizador y servidores de lenguaje: firma, integridad y origen de las descargas.
- Secretos: keyring, claves de API, contraseñas SSH y SQL, logs, sesiones guardadas y exportaciones.
- Entradas no confiables: secuencias de escape de la terminal, enlaces, archivos abiertos, repositorios ajenos, .xlr8/ de un proyecto, importaciones y navegador integrado.
- Ejecución de procesos: comillas y argumentos en shells, git, ssh, editores y linters.

Verificar cada hallazgo a mano y clasificarlo por gravedad. Corregir todos los críticos, altos y medios, con un test de regresión cuando sea posible; los bajos se corrigen o se justifican. No publicar los detalles de una vulnerabilidad hasta que haya una versión con el arreglo.

Aceptación: segunda pasada de la skill sin hallazgos críticos, altos ni medios abiertos, y funciones y rendimiento sin cambios.
```
