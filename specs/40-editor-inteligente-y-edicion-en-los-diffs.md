# SPEC 40 — Editor inteligente y edición en los diffs

> **Estado:** Implementado
> **Depende de:** SPEC 13 (visor y diffs), SPEC 17 (Source Control y hunks), SPEC 18 (editor), SPEC 19 (linters), SPEC 22 (editor fluido), SPEC 26 (servidores de lenguaje y snippets), SPEC 28 (editor dentro de otra ventana), SPEC 32 (valores de `.env`), SPEC 39 (diffs de imágenes)
> **Fecha:** 2026-12-23
> **Versión:** v1.15.0
> **Objetivo:** Dar al editor de código las ayudas que hoy fallan o faltan (tipos, marcado, auto-imports, lorem y colores) y usar ese mismo editor en el lado nuevo de los diffs. Además, vista previa de Markdown fiel a GitHub, menú de la app y teclas de línea al estilo de macOS.

---

## Por qué existe esta spec

La SPEC 26 trajo los servidores de lenguaje, pero varias de sus ayudas no llegan al usuario. Además, retocar un detalle visto en un diff obliga a abrir el archivo aparte.

Las tres partes van en una sola spec por decisión del usuario. La parte 3 se añadió durante la implementación, tras el paso 13, a petición suya. El plan termina cada parte antes de empezar la siguiente, así que cada paso deja la app usable.

**Regla de rendimiento (prioritaria sobre cualquier función):**

- Ningún proceso, lectura de disco ni diff en el hilo de UI.
- Sin sondeos. Con la app quieta no se redibuja nada.
- Ante una duda de diseño se elige la opción más ligera y se anota en **Decisiones**.

---

## Causas halladas

Se probaron los servidores instalados con los parámetros de inicio que envía xlr8, sobre el proyecto `website/` (Astro, Preact y alias `@/*`). Versiones: `astro-ls` 2.17.4, `typescript-language-server` 6.1.0 y TypeScript 6.0.3.

**Los servidores responden bien.** En `.tsx` y `.astro` dan diagnósticos, tipos, alias, `Astro.props`, props de componentes y auto-imports. El `languageId`, el `tsdk` y la raíz de ese proyecto son correctos. Los fallos están en cómo xlr8 usa las respuestas.

| Fallo | Causa | Origen |
| --- | --- | --- |
| `Ctrl+.` nunca ofrece nada en TS ni Astro | `lsp_request_code_actions_at_cursor` (`src/app/lsp_ui.rs`) envía `diagnostics` vacío. Con la lista vacía, los dos servidores devuelven 0 acciones; con el diagnóstico, devuelven «Add import from…». | Probado |
| Lo mismo, segunda causa | `parse_code_actions_response` (`src/lsp/manager.rs`) solo lee `edit.changes`. Los dos servidores usan `edit.documentChanges`. | Probado |
| El auto-import inserta el nombre sin el `import` | El `import` solo llega con `completionItem/resolve`. `editor_accept_completion_at` no lo espera. | Probado y leído |
| Un auto-import puede coger otro módulo | `CompletionResolved` busca el candidato por su nombre. Con dos módulos que exportan lo mismo, actualiza el primero. | Leído |
| No se ve de dónde viene un símbolo | `astro-ls` lo envía en `labelDetails.description`, que no se lee. En TS llega en `detail`, que el popup no muestra. | Probado y leído |
| `Ctrl+Space` dentro de una palabra la duplica | El prefijo termina en el cursor y al aceptar solo se reemplaza hasta ahí. | Leído |
| `$opt`, `class:list` y `aria-label` cortan el prefijo | `is_ident_char` (`src/files/complete.rs`) no admite `$`, `:` ni `-`. | Leído |
| Un snippet del servidor pierde su `import` | La rama `is_snippet` ignora `additional_edits`. | Leído |
| Hover, `F12`, firma y `Ctrl+.` no hacen nada al abrir | Solo el autocompletado espera a que el servidor arranque. El primer arranque de `astro-ls` superó los 20 s; los siguientes, unos 2 s. | Probado y leído |
| TypeScript sin `tsserver.js` | La extensión del equipo de desarrollo tiene TypeScript 7.0.2, que no lo trae. Funciona solo porque la extensión de Astro incluye la 6.0.3. | Probado |
| En un monorepo se usa otro TypeScript | `resolve_astro_tsdk` (`src/lsp/astro.rs`) deja de subir en la raíz del paquete y no ve el `node_modules` de la raíz del repositorio. | Leído |
| Un tipo nuevo en otro archivo tarda en verse | `lsp_notify_watched_dirs_changed` envía carpetas, no archivos, en `didChangeWatchedFiles`. | Leído, por confirmar |
| El mismo archivo en dos ventanas se desincroniza | Cada `FileView` tiene su `CodeBuffer`. Además, cerrar una envía `didClose` aunque la otra siga abierta. | Leído |

El paso 1 fija con un test las causas marcadas como leídas. Si alguna no se confirma, se busca la real y se corrige esta tabla.

---

## Alcance

### Dentro

Los textos de la interfaz van en inglés, como en el resto de la app. «Editor» es el de Files y, al terminar la parte 2, también el lado nuevo de un diff editable.

### Parte 1 · Ayudas del editor

#### A. Tipos en `.astro`, `.tsx`, `.jsx`, `.ts` y `.js`

1. **Quick Fix (`Ctrl+.`)** envía los diagnósticos que tocan el cursor o la selección, tal como los mandó el servidor. Lee `changes` y `documentChanges`, y pide `codeAction/resolve` si la acción llega sin su edición.
2. **Solo acciones sobre el archivo actual.** Una acción que toque otros archivos no se ofrece.
3. **Mientras el servidor arranca,** se guarda la última petición de cada tipo (completado, hover, definición, firma y Quick Fix) y se envía al estar listo. Se descarta si el texto o el cursor cambiaron.
4. **Aviso de arranque:** el popup muestra la fila «Loading types…» bajo los resultados locales. `F12`, `Ctrl+Shift+I` y `Ctrl+.` muestran ese mismo texto junto al cursor.
5. **Servidor sin instalar:** una franja en el editor, como la de «Changed on disk», dice «Types and imports for .astro need the Astro language server.», con **Install** y **Dismiss**.
    - **Install** usa la instalación de Settings › Extensions. Al terminar, el servidor arranca sin reabrir el archivo.
    - Si falta `npm`, lo dice y enlaza a Settings › Extensions.
    - **Dismiss** la oculta en esa sesión para ese lenguaje. Sustituye al aviso flotante actual.
    - xlr8 no descarga nada sin pulsar **Install**.
6. **TypeScript de la extensión:** una instalación sin `tsserver.js` sale en Settings › Extensions como «Needs repair», con el botón **Repair**, que instala las versiones del catálogo.
7. **Qué TypeScript se usa,** en este orden: el configurado, el más cercano subiendo hasta la raíz del repositorio, el de las extensiones de xlr8 y el global. Se salta cualquiera sin `tsserver.js`.
8. **Archivos cambiados:** `didChangeWatchedFiles` envía archivos concretos, con su tipo de cambio (creado, modificado o borrado).
9. **CSS:** `.postcss` usa el servidor de CSS, igual que `.pcss`.
10. **`<script>` y `<style>` de `.astro`** reciben tipos y propiedades de `astro-ls`, con tests propios.

#### B. Autocompletado de marcado

11. **Archivos:** `.html`, `.htm`, `.astro`, `.tsx`, `.jsx` y `.mdx`.
12. **Tabla propia, sin servidor:** elementos, atributos por elemento, eventos y valores enumerados. Va dentro del binario y responde al instante.
13. **Si el servidor también ofrece un nombre, gana el suyo,** que trae el tipo. La tabla rellena lo que falte.
14. **Dialectos:**

    | Dialecto | Archivos | Atributos | Eventos |
    | --- | --- | --- | --- |
    | HTML | `.html`, `.htm` | `class`, `for`, `tabindex`, `readonly` | `onclick`, `oninput` |
    | Astro | `.astro` | Los de HTML más `class:list`, `set:html`, `set:text`, `is:inline`, `is:global`, `is:raw`, `define:vars`, `client:*`, `server:defer`, `transition:*` | `onclick`, `oninput` |
    | JSX | `.tsx`, `.jsx`, `.mdx` | `className`, `htmlFor`, `tabIndex`, `readOnly`, `defaultValue`, `key`, `ref` | `onClick`, `onChange`, `onSubmit`, `onKeyDown` |

    `aria-*`, `data-*` y `role` valen en los tres.
15. **Valores enumerados** frecuentes: `type` de `input` y `button`, `target`, `rel`, `loading`, `decoding`, `method`, `autocomplete`, `role`, los `aria-*` con valores fijos y los de `client:*` y `transition:*`.
16. **Al aceptar un atributo** se inserta `nombre=""` con el cursor dentro; un booleano, solo su nombre; un evento en JSX, `onClick={}` con el cursor dentro.
17. **Eventos en JSX:** la fila muestra su tipo (`MouseEventHandler`). Con servidor, el tipo exacto del elemento.
18. **Componentes:** sus props salen solo del servidor. Los atributos de la tabla no se ofrecen en una etiqueta que empieza por mayúscula.

#### C. Etiquetas y autocierre

19. **Por nombre:** en una posición de marcado, `h1` ofrece la etiqueta y aceptarla deja `<h1>|</h1>`. Fuera de ella (código TS, frontmatter, `<script>`, `<style>`) no se ofrece.
20. **Al escribir `>`** en una etiqueta de apertura se añade su cierre y el cursor queda en medio.
21. **No se añade cierre** si:
    - el elemento es vacío (`img`, `br`, `input`, `meta`, `link`, `hr` y los demás del estándar);
    - la etiqueta termina en `/>`;
    - ya existe un cierre que le corresponde;
    - el `>` está dentro de una cadena, un comentario o una expresión `{…}`.
22. **Elementos vacíos por nombre:** `<br>` en HTML y Astro, `<br />` en JSX.
23. **Al escribir `</`** se completa el nombre de la etiqueta abierta más cercana.
24. **`Enter` entre `<div>` y `</div>`** abre una línea indentada en medio, como ya pasa con las llaves.
25. **Fragment:** en `.tsx`, `.jsx` y `.mdx`, `<>` se convierte en `<>|</>`. También en `.astro`, que lo admite.
26. **Genéricos y comparaciones** no cambian: `Array<T>`, `useState<string>()`, `a < b`, `<T,>(x: T)` y `<T extends U>(x: T)`. `.ts` y `.js` nunca autocierran etiquetas.
27. **Deshacer:** el carácter escrito y el cierre añadido son un solo paso.
28. **Opción nueva** `code_editor.auto_close_tags` (`true`), con interruptor en Settings › Files › Code Editor.

#### D. Auto-imports

29. **Al escribir** dos o más letras, el popup incluye símbolos sin importar del proyecto y de sus dependencias. La fila muestra a la derecha su módulo (`@/libs/clipboard`).
30. **Dos módulos con el mismo nombre** dan dos filas, y cada una importa del suyo.
31. **Orden:** coincidencia exacta, después lo que ya está al alcance y al final los auto-imports. Entre estos, primero las rutas del proyecto (alias o relativas) y luego los paquetes.
32. **Aceptar** inserta el nombre y añade el `import`, o lo une a uno existente, en un solo paso de deshacer.
33. **Si el `import` aún no ha llegado,** se espera hasta 500 ms sin bloquear la interfaz. Si se sigue escribiendo o se agota ese tiempo, entra el nombre solo y el `import` se añade al llegar, como un paso propio.
34. **`Ctrl+Space` sobre una palabra,** con el cursor al inicio, dentro o al final, busca la palabra entera y al aceptar la reemplaza entera.
35. **Palabra sin definir:** si tiene un diagnóstico, `Ctrl+Space` pide también sus Quick Fix y pone arriba los que añaden el `import`, sin repetir los que ya están.
36. **Sin duplicados:** si el archivo ya importa ese nombre de ese módulo, no se añade otra vez.
37. **Solo con servidor.** Sin él rigen los puntos 4 y 5; xlr8 no crea un índice propio.
38. **Otros lenguajes** (Rust, Python, Go) usan el mismo camino si su servidor lo ofrece.

#### E. `lorem` y `loremN`

39. **`lorem`** inserta 30 palabras. **`loremN`** inserta exactamente N, de 1 a 1 000. Con otro número no se ofrece nada.
40. **Texto** siempre igual: empieza por «Lorem ipsum dolor sit amet», con mayúsculas y puntos, y termina en punto. Va en una sola línea.
41. **Dónde:** en cualquier archivo editable. Aparece desde `lor`, con la insignia `Snip` y el texto en la previsualización.
42. **Aceptar** es un solo paso de deshacer. Un snippet del usuario con el prefijo `lorem` sustituye al de 30 palabras. `code_editor.snippets.enabled: false` lo apaga.

#### F. Recuadros de color

43. **Un recuadro con el color** justo antes del valor, dentro de la línea: `■ #fff`. Con transparencia, sobre un fondo de cuadros. Ocupa dos columnas visuales y no cambia el texto del archivo.
44. **CSS** (`.css`, `.scss`, `.less`, `.pcss`, `.postcss` y los `<style>` de `.astro` y `.html`):
    - `#rgb`, `#rgba`, `#rrggbb` y `#rrggbbaa`;
    - `rgb()`, `rgba()`, `hsl()` y `hsla()`, con comas o con espacios y `/`;
    - `hwb()`, `lab()`, `lch()`, `oklab()` y `oklch()`;
    - `color()` con los espacios predefinidos de CSS Color 4;
    - los 148 nombres de color y `transparent`, solo en valores de propiedades que admiten color;
    - `none`, porcentajes y las unidades de ángulo.
45. **`var(--x)`** muestra el color de su definición en el mismo documento, siguiendo hasta 8 referencias. Con varias definiciones gana la última anterior; si no hay, la primera. Si no existe, usa el valor alternativo; si tampoco hay, no hay recuadro.
46. **Otros archivos** (JS, TS, JSX, TSX, Astro, JSON, HTML, SVG, TOML, YAML y demás lenguajes con resaltado): solo dentro de cadenas y atributos. Incluye `bg-[#fff]` de Tailwind y `style="…"`. Los nombres cuentan solo en atributos de color (`fill`, `stroke`, `color`, `stop-color`…). Nunca en comentarios ni en texto suelto.
47. **Un hexadecimal** necesita 3, 4, 6 u 8 dígitos y que no le siga otra letra, número, `_` ni `-`. Un ancla como `href="#add"` no cuenta.
48. **Coste:** se analizan solo las líneas visibles y se guardan hasta que cambian. Las variables CSS se calculan en `lint-worker` tras una pausa al escribir.
49. **Servidor:** si declara `colorProvider`, se piden sus colores tras 300 ms sin escribir. Se añaden solo donde xlr8 no encontró uno, por ejemplo una clase de Tailwind.
50. **Sin recuadros** en archivos de solo lectura por tamaño ni en un `.env` con los valores ocultos.
51. **Opción nueva** `code_editor.color_swatches` (`true`), con interruptor en Settings › Files › Code Editor.

#### G. Paleta de color

52. **Se abre** al dejar el puntero 300 ms sobre el recuadro o el valor, o con un clic en el recuadro. Sobre un color gana a la ayuda de tipos.
53. **Contenido:** cuadro de saturación y brillo, tono, opacidad, color original junto al nuevo y el texto resultante.
54. **Clic en el texto** cambia el formato: HEX → RGB → HSL → OKLCH. OKLCH solo se ofrece en CSS y en atributos `style`.
55. **El archivo cambia en vivo.** Todo lo hecho con la paleta abierta es un solo paso de deshacer.
56. **Cerrar:** `Enter`, un clic fuera o alejar el puntero conservan el cambio; `Esc` vuelve al original.
57. **Se conserva el estilo:** comillas, mayúsculas del hexadecimal, y comas o espacios en `rgb()` y `hsl()`. `#fff` sigue corto si el color lo permite. Bajar la opacidad de `#rrggbb` da `#rrggbbaa`. Un nombre pasa a HEX al cambiarlo.
58. **Un color fuera de sRGB** se dibuja con el más cercano y su texto no cambia hasta que se edita.
59. **`var(--x)`** no abre paleta: muestra el valor y un enlace a su definición.
60. **Un color que solo conoce el servidor** usa `colorPresentation` para escribir el resultado.
61. **Teclado:** `Editor: Edit Color` en la paleta de comandos la abre en el color bajo el cursor. `Tab` cambia de control y las flechas lo ajustan.

### Parte 2 · Edición en los diffs

#### H. Qué diffs se editan

62. **Se edita el lado que es el archivo del disco:**

    | Diff | Lado nuevo |
    | --- | --- |
    | All, Unstaged | Editable |
    | Staged, commit, stash | Solo lectura |
    | Comparación de textos sin archivo (cliente de APIs) | Solo lectura, sin **Open file** |

63. **Solo lectura:** la cabecera muestra «Read-only» y el botón **Open file**, que abre el archivo del disco en Files, en la línea que se estaba viendo. Sustituye a «Show file». Si el archivo ya no existe, el botón está desactivado.
64. **El lado antiguo** nunca se edita y conserva lo que hace hoy.
65. **Casos:**

    | Archivo | Qué pasa |
    | --- | --- |
    | Nuevo sin seguimiento | Editable; el lado antiguo está vacío |
    | Renombrado | Se edita con su nombre nuevo |
    | Borrado | Solo lectura: «This file was deleted.» |
    | En conflicto | Editable como texto, con sus marcas. Sin **Stage** ni **Discard** por hunk |
    | Imagen o PDF | Como en la SPEC 39 |
    | SVG | Sus líneas se editan |
    | Otro binario | «Binary file changed», como hoy |
    | Más de 5 MB o 100 000 líneas | Solo lectura, con el mismo límite que Files |
    | Submódulo | Solo lectura |

#### I. Editar

66. **El diff abre en lectura,** como hoy: `[` y `]` saltan entre hunks.
67. **Un clic en el lado nuevo** pone el cursor en ese punto. **`Enter`** lo pone en el primer cambio visible.
68. **`Esc`** cierra primero el popup, la paleta o el snippet activos. Si no hay ninguno, vuelve a la lectura.
69. **`F7`, `Shift+F7` y `Alt+V`** funcionan en los dos estados. Al cambiar de vista se conservan cursor y selección.
70. **Es el mismo editor:** lint y diagnósticos, hover, firma, `F12`, Quick Fix, `F8`, autocompletado, auto-imports, snippets, `lorem`, colores, autocierre, comentarios, mover y duplicar líneas, formato, autoguardado, deshacer y guardado atómico.
71. **En la vista en línea** el cursor salta las filas borradas. Seleccionar o copiar a través de ellas toma solo las líneas nuevas.
72. **Líneas plegadas:** si el cursor entra en un tramo plegado, se despliega.
73. **Un archivo sin cambios** respecto al otro lado sigue abierto y editable. No se cierra al deshacer el último cambio.
74. **`F12`** abre la definición en Files, y `Alt+←` vuelve al diff.

#### J. Diff en vivo

75. **La tecla se ve en el siguiente frame:** el texto sale del editor, no del último diff. Las filas se ajustan al momento al añadir o quitar líneas.
76. **El diff se recalcula en `diff-worker`** 150 ms después de la última tecla, o el doble de lo que tardó el anterior si es más. El lado antiguo se guarda y no se vuelve a pedir a git en cada cambio.
77. **Un resultado antiguo se descarta** si el texto ya cambió.
78. **Al llegar el resultado,** la línea del cursor queda a la misma altura de la pantalla. Sin cursor, se conserva la primera línea visible. El cursor, la selección y los pliegues abiertos no cambian.
79. **Los hunks y sus botones** usan siempre el diff del texto actual. Mientras se recalcula están desactivados.

#### K. Un archivo, un contenido

80. **Todas las vistas de un archivo** (Files, otra ventana de Files o un diff) comparten contenido, cambios sin guardar e historial de deshacer. Cada una tiene su cursor, selección, desplazamiento y pliegues.
81. **Escribir en una** se ve en las demás en el mismo frame. `Ctrl+Z` en cualquiera deshace el último cambio, sin importar dónde se hizo.
82. **Guardar en una** las deja todas guardadas.
83. **Un servidor ve un solo documento** por archivo: se abre con la primera vista y se cierra con la última.
84. **Cerrar un diff con cambios sin guardar,** abrir otro diff en su lugar o salir de la app preguntan **Save**, **Don't Save** o **Cancel**, como en Files. No preguntan si el archivo sigue abierto en otra vista, salvo al salir.
85. **Cambiar entre All, Unstaged y Staged** no pierde los cambios sin guardar. En Staged se ve el índice, y la cabecera mantiene el punto de «sin guardar».
86. **Cambios fuera de xlr8:** sin cambios sin guardar, se recarga conservando la posición. Con ellos, sale la franja «Changed on disk» con **Reload** y **Keep Mine**, y «Deleted on disk» si se borró.
87. **Una operación de git** (checkout, stash, discard del archivo) sigue esa misma regla.

#### L. Stage y Discard por hunk

88. **Stage con cambios sin guardar:** guarda el archivo sin formatearlo, recalcula el diff y prepara el hunk que contiene esa misma línea. Si guardar falla, no se prepara nada. Si el hunk ya no está, sale el aviso actual «Hunk changed, refreshing».
89. **Discard es una edición más:** devuelve las líneas del hunk al texto del lado antiguo y `Ctrl+Z` las recupera.
    - Si no había cambios sin guardar, después guarda.
    - Si los había, el archivo queda sin guardar.
90. **La confirmación de Discard** sigue dependiendo de `source_control.confirm_discard`. Su texto pasa a decir que se puede deshacer con `Ctrl+Z`.
91. **Unstage** no cambia: actúa sobre el índice.
92. **Stage y Discard de un archivo entero** o de todos, desde el panel, siguen actuando sobre el disco. Si alguno de esos archivos tiene cambios sin guardar, preguntan antes: **Save and Continue** o **Cancel**.
93. **Archivo que no se puede editar** (por tamaño): Stage y Discard por hunk funcionan como en la v1.14.0.

#### M. `.env`

94. **Los valores salen ocultos en todos los diffs,** en los dos lados: también en staged, commits y stash. Usa la regla del editor (`opens_hidden`) y `project.hide_env_values`.
95. **Se ve qué líneas cambian,** pero no qué parte del valor. Mientras estén ocultos no se puede editar, copiar ni buscar.
96. **El ojo de la cabecera y `Ctrl+Shift+V`** los muestran en esa vista.
97. **Stage** funciona con los valores ocultos. **Discard** también, salvo con cambios sin guardar: entonces pide mostrar antes los valores.

### Parte 3 · Markdown, menú de la app y teclas

#### Ñ. Vista previa de Markdown en los diffs

103. **Un diff de `.md`, `.markdown` o `.mdx`** tiene el botón de vista previa en su cabecera. `Ctrl+Shift+V` hace lo mismo.
104. **Lado a lado** se ven las dos versiones dibujadas, antigua y nueva, con desplazamiento común. **En línea** se ve solo la nueva.
105. **Los bloques que cambian** llevan una franja y un fondo suave: rojo en la antigua y verde en la nueva.
106. **Vale para todos los diffs:** All, Unstaged, Staged, commits y stash. Las imágenes locales salen del disco.
107. **En un diff editable** la vista previa sigue el texto sin guardar. Volver al código conserva cursor y posición.

#### O. Vista previa fiel a GitHub

108. **Imágenes en línea:** varias insignias en un párrafo salen en la misma fila, a la altura del texto, y saltan de línea si no caben. Una imagen dentro de un enlace lo abre.
109. **HTML que admite GitHub,** dibujado y mezclado con Markdown: títulos, párrafos, `div`, `center`, enlaces, énfasis, código, `kbd`, `sub`, `sup`, `ins`, `del`, `br`, `hr`, listas, citas, tablas, `pre`, `details` e `img`. `align` vale a la izquierda, al centro y a la derecha.
110. **`<picture>`** elige la fuente según el tema claro u oscuro de xlr8 (`prefers-color-scheme`). También valen los sufijos `#gh-dark-mode-only` y `#gh-light-mode-only`.
111. **Nunca se dibujan ni se ejecutan** `script`, `style`, `iframe` ni comentarios. Una etiqueta desconocida muestra solo su contenido.
112. **Direcciones de las imágenes:** relativas al archivo; con `/` inicial, a la raíz del repositorio; con `%20` y con `?raw=true`; `github.com/…/blob/…`, a su archivo; y `data:`. Tamaños en píxeles y en porcentaje.
113. **Una imagen que falla** deja su texto alternativo y el motivo en el tooltip, y se reintenta al volver a abrir el documento. Un GIF muestra su primer fotograma.
114. **Emojis por nombre** (`:rocket:`), con la lista de GitHub. No dentro del código.
115. **Aspecto de GitHub:** ancho máximo de lectura, línea bajo `h1` y `h2`, tablas con filas alternas, `kbd` con borde, y avisos con su icono y color. Los colores salen del tema de xlr8.
116. **`markdown.remote_images`** sigue mandando. Con la opción apagada no se hace ninguna petición. Sin cookies ni credenciales, y con los límites actuales de tamaño, tiempo y memoria.

#### P. Acciones que borran

117. **Todas las opciones que borran** en un menú llevan icono y texto en rojo, sin fondo. Al señalarlas con el ratón o el teclado, fondo rojo con icono y texto en blanco. «Move to Trash» y «Delete Permanently» se ven igual.

#### Q. Menú de la app

118. **Arriba a la izquierda** se lee `xlr8 / <lo que se usa>`, por ejemplo `xlr8 / Claude Code`. Con las pestañas en la barra superior se ve solo `xlr8`, porque ellas ya dicen el resto.
119. **Clic en `xlr8`** abre un menú. Cada fila tiene icono, nombre y atajo, el que esté configurado:
     - About xlr8;
     - Settings, Command Palette;
     - New Terminal, New Group;
     - Sessions (barra izquierda), Tools Panel (barra derecha), Files, Source Control, Project, Browser;
     - Stats, Remote;
     - Check for Updates, Documentation;
     - Exit xlr8.
120. **Se quitan los iconos de la derecha:** Sessions, Tools, Stats, Remote y Settings. Quedan el botón de actualización y los de la ventana.
121. **Los paneles abiertos** llevan una marca en su fila. Con un dispositivo conectado a Remote, `xlr8` lleva un punto de color y la fila lo dice.
122. **Teclado:** la acción `app_menu` lo abre; sin atajo por defecto y configurable. Flechas, `Enter` y `Esc` como en los demás menús.
123. **La barra se sigue arrastrando** desde cualquier punto libre, también desde el texto a la derecha de `xlr8`.

#### R. Borrar y seleccionar por líneas

124. **Windows y Linux, en el campo de entrada, el editor y los campos de texto de xlr8:**

| Tecla | Acción |
| --- | --- |
| `Ctrl+Backspace` y `Ctrl+Del` | Borra una palabra, como hoy |
| `Alt+Backspace` | Borra desde el cursor hasta el inicio de la línea. Ya en el inicio, la une con la anterior |
| `Alt+Del` | Borra desde el cursor hasta el final de la línea |
| `Ctrl+Shift+←` y `→` | Selecciona por palabras, como hoy |
| `Alt+Shift+←` y `→` | Selecciona hasta el inicio o el final de la línea |

125. **En la terminal y las TUI,** `Alt+Backspace` y `Alt+Del` envían lo que cada programa entiende: `Ctrl+U` y `Ctrl+K`, o `Ctrl+Home` y `Ctrl+End` en PowerShell y `cmd` de Windows.
126. **Selección con el teclado en cualquier terminal o TUI:** `Ctrl+Shift` con flechas extiende por palabras o filas, y `Alt+Shift`, hasta el borde de la fila o de la pantalla. Empieza en el cursor. `Ctrl+Shift+C` copia, y `Esc` o escribir la quita.
127. **Son acciones configurables** en `keybindings`. Quitarles el atajo devuelve la tecla al programa.
128. **macOS** usa lo mismo con sus teclas: `Option` para palabras y `Cmd` para líneas.

#### N. Medición y release v1.15.0

98. **`--bench typing`** gana dos medidas: tecla a `present` en el editor de Files y en un diff editable.
99. **Línea base de la v1.14.0** antes de tocar nada más, en `docs/PERFORMANCE.md`: `--bench perf`, `--bench typing`, `--bench files` y tamaño del binario.
100. `Cargo.toml` a `1.15.0`, `CHANGELOG.md`, `README.md` y `schemas/config.schema.json`.
101. Se actualizan `docs/editor.md`, `docs/configuration.md`, `docs/shortcuts.md`, `docs/source-control.md`, la documentación de la vista previa de Markdown, `docs/PERFORMANCE.md`, `docs/manual-tests.md`, `docs/ROADMAP.md` y `docs/SPEC-PLAN.md`. `docs/editor.md` deja de decir que el diff de un `.env` muestra sus valores.
102. Website: `website/src/config/release.ts`, después de publicar el tag.

### Fuera de alcance

- Editor de conflictos de 3 vías y stage por línea.
- Editar el índice, un commit o un stash.
- Índice propio de símbolos sin servidor de lenguaje.
- Emmet completo: `ul>li*3`, `.card`, `div#id`.
- Renombrar a la vez la etiqueta de apertura y la de cierre.
- Servidor de lenguaje para `.mdx`. Recibe marcado, `lorem` y colores.
- Tipos de componentes `.astro` importados desde `.ts` o `.tsx` (`@astrojs/ts-plugin`).
- `color-mix()`, `light-dark()`, la sintaxis `rgb(from …)` y variables CSS definidas en otro archivo.
- Colores numéricos como `0xff0000`.
- Reemplazar texto, bandeja Problems, plegado de código y ajuste de línea dentro de un diff.
- Usar el servidor nativo de TypeScript 7.
- Fórmulas matemáticas, GIF animados, vídeo y menciones `@usuario` o `#123` en la vista previa de Markdown.
- Editar o borrar en un programa el texto seleccionado con el punto 126: esa selección es de xlr8 y sirve para copiar.

---

## Modelo de datos

Dos claves nuevas en `config.json`. `session.json`, `state.json` y los demás archivos conservan su formato.

### Configuración (`src/config/mod.rs`)

```rust
pub struct CodeEditorConfig {
    // …
    /// Insert the closing tag in HTML, Astro and JSX.
    pub auto_close_tags: bool, // true
    /// Draw a swatch before each color.
    pub color_swatches: bool, // true
}
```

### Servidores de lenguaje (`src/lsp/`)

```rust
pub struct CompletionEntry {
    // …
    /// Position in the server's answer: tells apart two entries with one name.
    pub id: u32,
    /// Module an auto-import comes from (`labelDetails.description` or `detail`).
    pub source: Option<String>,
}

pub enum ServerState {
    // …
    /// Installed without a usable `tsserver.js`.
    NeedsRepair,
}
```

- `LspEvent::CompletionResolved` lleva el `id`. `WordCandidate` gana `id` y `source`.
- `ManagedServer` guarda los últimos diagnósticos de cada documento como JSON sin tocar, para `codeAction`. Su `deferred_completion` pasa a una petición pendiente por tipo.
- `ExtensionStatus` gana `NeedsRepair`.
- `initialize` declara `codeAction.resolveSupport`, `codeAction.dataSupport`, `completionItem.labelDetailsSupport`, `definition.linkSupport` y `colorProvider`.

### Marcado (`src/files/markup.rs` y `src/files/markup_data.rs`)

```rust
pub enum Dialect { Html, Astro, Jsx }

/// What the cursor is in.
pub enum MarkupContext<'a> {
    /// Not markup: code, frontmatter, script, style, string or comment.
    Code,
    Text,
    TagName { closing: bool },
    AttrName { tag: &'a str },
    AttrValue { tag: &'a str, attr: &'a str },
}
```

El contexto se calcula leyendo hacia atrás como mucho 400 líneas. Si no basta, devuelve `Code` y no se ofrece ni se cierra nada.

### Colores (`src/files/colors.rs`)

```rust
pub enum ColorFormat { Hex, Rgb, Hsl, Hwb, Lab, Lch, Oklab, Oklch, Function, Named, Variable, Server }

pub struct ColorSpan {
    pub start: u32,
    pub end: u32,
    /// sRGB, 0..=1, with alpha.
    pub rgba: [f32; 4],
    pub format: ColorFormat,
}
```

`src/ui/viewer/color_popup.rs` dibuja la paleta. Reutiliza las conversiones HSV de `src/ui/settings/color_picker.rs`.

**Columnas del recuadro:** una sola función traduce entre columna del texto y columna dibujada. La usan el dibujo, el cursor, los clics, la selección, el ajuste de línea y el desplazamiento horizontal.

### Diffs editables

```rust
pub struct DiffView {
    // …
    /// The file on disk, in the editable modes (All and Unstaged).
    pub editor: Option<Box<FileView>>,
    /// The new side has the keyboard.
    pub editing: bool,
    /// When to compute the diff again.
    pub diff_due: Option<Instant>,
}

pub struct DiffJob {
    // …
    /// Text of the editor instead of the file on disk, and its version.
    pub new_text: Option<(Arc<str>, u64)>,
    /// Old side already read: git is not asked again.
    pub old_text: Option<Arc<str>>,
}
```

- **Sin duplicar el editor:** `TabView::file` y `TabView::file_mut` devuelven `DiffView::editor` mientras se edita, como ya hacen con las ventanas de API y SQL. Las teclas y las ayudas llegan por el mismo código que en Files.
- **Todas las vistas de archivo:** `TabView::file_views_mut` recorre las pestañas de Files y el editor de los diffs. Carga, guardado, diagnósticos, temporizadores y recarga pasan a usarla.

### Contenido compartido (`src/files/code_buffer.rs`)

```rust
/// Lines `start..start + removed` replaced by `added`.
pub struct LineSplice {
    pub start: usize,
    pub removed: usize,
    pub added: Vec<String>,
}
```

- Cada vista tiene su `CodeBuffer`. Un cambio en una emite sus `LineSplice` y `App` los aplica a las demás vistas de la misma ruta, con la misma versión y ajustando su cursor.
- El historial de deshacer es uno solo y pasa a la vista que recibe el teclado.
- Una vista nueva de un archivo ya abierto copia su contenido en vez de leer el disco.
- `App` cuenta las vistas de cada ruta para enviar un solo `didOpen` y un solo `didClose`.

**Dependencias:** ningún crate nuevo en `Cargo.lock`.

---

## Plan de implementación

> En cada paso: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, y clippy y tests con `--no-default-features`.

**Parte 1**

1. **Medir y reproducir** (puntos 98 y 99). Medidas nuevas de `--bench typing`, línea base y un test que falle por cada causa de la tabla.
2. **Servidor de prueba:** ampliar el servidor falso de los tests con respuestas reales grabadas de `astro-ls` y `typescript-language-server`.
3. **Quick Fix** (puntos 1 y 2).
4. **Arranque** (puntos 3 y 4): peticiones pendientes y «Loading types…».
5. **Instalación y TypeScript** (puntos 5 a 7): franja, **Repair** y búsqueda del `tsserver.js`.
6. **Archivos cambiados, `.postcss` y zonas de Astro** (puntos 8 a 10).
7. **Prefijo y palabra entera** (punto 34): `$`, `:` y `-` según el contexto.
8. **Auto-imports** (puntos 29 a 33 y 35 a 38).
9. **`lorem`** (puntos 39 a 42).
10. **Contexto de marcado:** `markup.rs` con sus tests, sin cambios visibles.
11. **Autocierre** (puntos 20 a 28) y su opción.
12. **Etiquetas y atributos** (puntos 11 a 19): tabla, popup y mezcla con el servidor.
13. **Análisis de colores** (puntos 44 a 47): `colors.rs` con sus tests, sin dibujar.
14. **Recuadros** (puntos 43, 48, 50 y 51): columnas, dibujo y opción.
15. **Variables CSS y colores del servidor** (puntos 45 y 49).
16. **Paleta** (puntos 52 a 61).
17. **Medición intermedia.** Si algo empeora, se corrige antes de seguir.

**Parte 2**

18. **Contenido compartido** (puntos 80 a 83) entre ventanas de Files.
19. **`file_views_mut`:** carga, guardado, diagnósticos y temporizadores la usan. Sin cambios visibles.
20. **Diff desde memoria** (puntos 76 y 77): `DiffJob` con texto y lado antiguo guardado.
21. **Valores de `.env`** (puntos 94 a 96) en todos los diffs, aún de solo lectura.
22. **Editar lado a lado** (puntos 62 a 70, 72 a 75, 78 y 79).
23. **Editar en línea** (punto 71).
24. **Cierre, modos y cambios externos** (puntos 84 a 87).
25. **Stage y Discard** (puntos 88 a 93 y 97).

**Parte 3**

26. **Menús que borran** (punto 117).
27. **Teclas de línea** (puntos 124, 125 y 128).
28. **Selección con el teclado** (puntos 126 a 128).
29. **Menú de la app** (puntos 118 a 123).
30. **Markdown como GitHub** (puntos 108 a 116).
31. **Vista previa en los diffs** (puntos 103 a 107).

**Final**

32. **Medición final** y, si algo empeora, corregirlo antes de seguir.
33. **Cierre** (puntos 100 a 102).

---

## Criterios de aceptación

### Tipos

- [x] En `.ts`, `.tsx`, `.jsx` y `.astro` de `website/`, con los servidores reales: diagnóstico al escribir, hover, miembros tras `.`, `F12`, firma y `Ctrl+.`.
- [x] `Ctrl+.` sobre un nombre sin importar ofrece «Add import from…» y aplicarlo es un paso de deshacer, con `changes` y con `documentChanges`. (test)
- [x] Un `import` con alias de `tsconfig.json` y de `jsconfig.json` resuelve su tipo y `F12` abre el archivo.
- [x] En `.astro` hay tipos en el frontmatter, `Astro.props`, `{…}`, props de componentes y `<script>`, y propiedades en `<style>`.
- [x] Un hover pedido durante el arranque se muestra al estar listo; si el cursor se movió, no. (test)
- [x] Sin servidor sale la franja con **Install**, una vez por lenguaje y sesión. Sin pulsarla no se descarga nada. (test)
- [x] Con TypeScript 7 en la extensión, Settings muestra **Repair** y tras usarlo hay `tsserver.js`.
- [x] En un monorepo con TypeScript en la raíz del repositorio se usa ese. (test)
- [x] Un tipo exportado en un archivo nuevo se ve en otro ya abierto sin reiniciar el servidor.

### Marcado

- [x] `cla` ofrece `class` en `.html` y `.astro`, y `className` en `.tsx` y `.jsx`; `class:list` solo sale en `.astro`. (test)
- [x] `oncl` ofrece `onclick` en HTML y Astro, y `onClick` en JSX. (test)
- [x] `<input type="` ofrece sus valores. (test)
- [x] Todo lo anterior funciona sin servidor instalado. (test)
- [x] `h1` y `Tab` dejan `<h1>|</h1>`; escribir `<h1>` también. (test)
- [x] `<img>`, `<br>`, `<input>`, `<meta>`, `<link>`, `<hr>` y `<Comp />` no reciben cierre. (test)
- [x] `<>` deja `<>|</>` en `.tsx` y `.jsx`. (test)
- [x] `Array<T>`, `useState<string>()`, `a < b`, `a > b`, `<T,>(x)` y `() => x` quedan intactos en `.tsx`. (test)
- [x] Un `Ctrl+Z` tras un autocierre quita el carácter y el cierre. (test)
- [x] Con `auto_close_tags: false` no se añade ningún cierre. (test)

### Auto-imports

- [x] Aceptar un símbolo del proyecto añade su `import`; un `Ctrl+Z` quita los dos. (test)
- [x] Si ya hay un `import` de ese módulo, el nombre se une a él. (test)
- [x] Dos módulos con el mismo nombre dan dos filas con su módulo, y cada una importa del suyo. (test)
- [x] `Ctrl+Space` al inicio, dentro y al final de `copyToClipboard` ofrece importarlo y aceptar no duplica texto. (test)
- [x] Una ruta con alias sale antes que un paquete. (test)
- [x] Si `resolve` tarda más de 500 ms, el nombre entra y el `import` llega después sin mover el cursor de su texto. (test)

### Lorem

- [x] `lorem` inserta 30 palabras; `lorem1`, `lorem10`, `lorem50` y `lorem1000`, exactamente las suyas. (test)
- [x] `lorem0` y `lorem1001` no ofrecen nada. (test)
- [x] El popup muestra el texto y aceptarlo es un paso de deshacer. (test)

### Colores

- [x] Cada formato del punto 44 da el color esperado, con ejemplos de CSS Color 4 y una tolerancia de 1/255 por canal. (test)
- [x] `var(--x)` toma el color de su definición; un ciclo no bloquea y no dibuja recuadro. (test)
- [x] En JS, TS, JSX, TSX, Astro, JSON, HTML, SVG, TOML y YAML, un color en una cadena o atributo lleva recuadro. (test)
- [x] `// #fff`, `#123` en texto, `# abc` en YAML y `href="#add"` no lo llevan. (test)
- [x] Con recuadros en la línea, el cursor, los clics, la selección y el ajuste de línea caen en el carácter correcto. (test)
- [x] Mover la paleta 50 veces y cerrar es un solo paso de deshacer; `Esc` deja el texto original. (test)
- [x] Cambiar de formato conserva comillas, y HEX → RGB → HSL → HEX da el mismo color. (test)
- [x] El recuadro y la paleta se ven bien en tema claro y oscuro, al 100, 150 y 200 %.

### Diffs

- [x] All y Unstaged se editan lado a lado y en línea. Staged, commits y stash no, y muestran **Open file**. (test)
- [x] `[` y `]` saltan en lectura y se escriben al editar. (test)
- [x] Cada ayuda del punto 70 funciona en un diff.
- [x] Escribir, añadir y borrar líneas no cambia la altura de la línea del cursor en la pantalla al llegar el diff. (test)
- [x] Un diff calculado sobre un texto anterior se descarta. (test)
- [x] Escribir en el diff cambia Files en el mismo frame y al revés; el deshacer es común. (test)
- [x] Con el archivo en Files y en un diff, el servidor recibe un `didOpen`, y un `didClose` al cerrar la última vista. (test)
- [x] Cerrar o sustituir un diff con cambios sin guardar pregunta, salvo si el archivo sigue abierto. (test)
- [x] **Stage** con cambios sin guardar guarda y prepara solo ese hunk. (test con un repositorio real)
- [x] **Discard** quita el hunk y `Ctrl+Z` lo recupera, con y sin cambios previos sin guardar. (test)
- [x] Cada fila de la tabla del punto 65 se comporta como dice. (test, salvo imagen y PDF)
- [x] Un cambio externo recarga el diff limpio y muestra la franja en uno con cambios. (test)
- [x] El guardado conserva CRLF y BOM. (test)
- [x] Un `.env` sale oculto en All, Unstaged, Staged, commit y stash, en los dos lados, y no se puede copiar ni buscar. (test)

### Markdown, menú y teclas

- [x] El `README.md` de xlr8 se ve como en GitHub: insignias en una fila y centradas, enlaces, captura y bloques HTML, sin etiquetas a la vista. (test de estructura y revisión visual)
- [x] Cada etiqueta del punto 109 y cada dirección del punto 112 tiene su caso. `script`, `style` y comentarios no dejan texto. (test)
- [x] Con `markdown.remote_images` apagado no sale ninguna petición. (test)
- [x] Un diff de `.md` muestra las dos versiones y marca solo los bloques que cambian, en All, Staged y un commit. (test)
- [x] «Move to Trash» y «Delete Permanently» se dibujan igual en reposo y señalados. (test)
- [x] El menú de `xlr8` abre todo lo que abrían los iconos retirados y muestra los atajos configurados. (test)
- [x] `Alt+Backspace`, `Alt+Del` y las selecciones del punto 124 funcionan en el campo de entrada, el editor y los campos de texto. (test)
- [ ] `Alt+Backspace` borra la línea en PowerShell, bash y Claude Code. (test de bytes y prueba manual) **Pendiente:** el test de bytes pasa; falta la prueba manual, en `docs/manual-tests.md`.
- [x] `Ctrl+Shift` y `Alt+Shift` con flechas seleccionan en un shell y en una TUI a pantalla completa, y `Ctrl+Shift+C` copia lo seleccionado. (test)

### Rendimiento y cierre

Seis ejecuciones alternadas frente a la v1.14.0, en la misma máquina y por medianas:

- [x] Tecla a `present` en el editor de Files: media y p99 ≤ +5 % sobre la línea base del paso 1, con recuadros visibles y el servidor activo.
- [ ] Tecla a `present` en un diff de 10 000 líneas: p99 ≤ el del editor de Files + 10 %, y ningún frame de más de 8 ms causado por la llegada de un diff. **Cumple en parte:** p99 6,65 ms, un 2,5 % más que el editor de Files. La llegada más larga es de 5,8 ms en la mediana, pero una de las seis ejecuciones tuvo una de 8,19 ms.
- [ ] `--bench files` y `--bench perf`: ninguna medida empeora más de un 5 %, y las que tienen límite en `docs/PERFORMANCE.md` lo cumplen. **No se cumple en dos medidas sin límite propio:** `tab_uncached_ms` sube un 7 % (0,1 ms, con rangos que se solapan) y el frame más largo de `--bench files`, un 8,5 %. El resto cumple.
- [ ] Con un archivo con colores y un diff editable abiertos y el servidor listo, 10 s sin tocar nada: 0 redibujados y CPU de xlr8 ≤ 0,1 %. **No se cumple del todo:** 0 redibujados salvo en una de seis ejecuciones del diff, con 3. La CPU en la app fue de 0, 16 y 16 ms en tres ventanas de 10 s (hasta 0,16 %); la v1.14.0, entre 16 y 172 ms.
- [x] Analizar los colores de una pantalla de 60 líneas tarda menos de 0,2 ms, y calcular el contexto de marcado, menos de 0,1 ms. (test en release)
- [x] Sin abrir archivos, la memoria en reposo sube como mucho 1 MB y no hay hilos nuevos.
- [x] El binario crece como mucho 512 KiB y `Cargo.lock` no gana ningún crate.
- [ ] CI pasa en Windows, Ubuntu y macOS, con y sin las features por defecto. **Pendiente:** necesita el push. En Windows pasan fmt, clippy y tests con y sin las features por defecto.

---

## Decisiones

**Elegidas por el usuario:**

- **Sí:** una sola spec para las dos partes. **No:** dividirla en dos versiones, que era la recomendación.
- **Sí:** Stage guarda antes y Discard es una edición que se deshace. **No:** guardar siempre ni bloquear los botones.
- **Sí:** editar tras un clic o `Enter`. **No:** cursor activo al abrir, que quitaría `[` y `]` y dejaría escribir sin querer.
- **Sí:** auto-imports solo del servidor, con aviso e instalación. **No:** índice propio de TS y JS, por memoria y por posibles imports equivocados.
- **Sí:** un archivo en conflicto se edita como texto, sin botones de hunk. **No:** solo lectura.
- **Sí:** `.env` oculto en todos los diffs. **No:** seguir mostrándolo en staged, commits y stash.
- **Sí:** fuera de CSS, colores solo en cadenas y atributos. **No:** en cualquier parte.

- **Sí:** añadir la parte 3 a esta spec antes de la medición final. **No:** dejarla para otra versión.
- **Sí:** quitar los iconos de la barra superior y llevarlos al menú de `xlr8`.

**De la parte 3, tomadas al escribirla; el usuario las revisa al final:**

- **Sí:** `Alt+Backspace` borra del cursor al inicio, como `Cmd+Backspace` en macOS. **No:** la línea entera con lo que hay a la derecha, que perdería texto sin querer. Con el cursor al final es lo mismo.
- **Sí:** el rojo del punto 117 en todos los menús. **No:** solo en Files, que dejaría dos estilos para lo mismo.
- **Sí:** selección con teclado como acciones de `keybindings`. **No:** una opción aparte; quien use esas teclas en un programa las libera ahí.
- **Sí:** un subconjunto propio de HTML. **No:** un motor web dentro de la vista previa, por memoria y por seguridad.

**Propuestas, se confirman al aprobar la spec:**

- **Sí:** el diff contiene un `FileView`. Es el camino que ya usan las ventanas de API y SQL, y evita un segundo editor.
- **Sí:** un `CodeBuffer` por vista, con los cambios replicados y un solo historial. **No:** un contenido único con `Rc<RefCell>`, que obligaría a reescribir los préstamos de todo el editor. El coste es otra copia del texto, de 5 MB como mucho.
- **Sí:** tabla propia de HTML, Astro y JSX. Funciona sin servidor y en `.mdx`.
- **Sí:** los tipos y las props de componentes, solo del servidor. **No:** deducirlos con reglas propias.
- **Sí:** esperar el `import` hasta 500 ms. **No:** insertar siempre primero el nombre, que daría dos pasos de deshacer.
- **Sí:** el módulo a la derecha de la fila, solo en auto-imports. Matiza la SPEC 26, que dejó el popup sin detalles.
- **Sí:** el recuadro ocupa columnas propias. **No:** dibujarlo encima del texto o en el margen, donde no se sabría a qué color pertenece si hay varios.
- **Sí:** los colores del servidor solo completan los de xlr8. Así el recuadro no espera a un proceso externo ni parpadea.
- **Sí:** `Esc` en la paleta vuelve al color original.
- **Sí:** TypeScript 6 en la extensión. **No:** la 7, que no trae `tsserver.js`, necesario para los dos servidores.
- **Sí:** Stage no formatea al guardar. Formatear podría mover o cambiar el hunk elegido.
- **Sí:** preguntar antes de un Stage o Discard de archivo entero con cambios sin guardar. **No:** actuar sobre el disco en silencio, que dejaría fuera lo que se ve en pantalla.
- **Sí:** máximo de 1 000 palabras en `loremN`. Evita pegar un texto enorme por una errata.
- **No:** opción para apagar la edición en los diffs. Abren en lectura y no estorba.

### Desviaciones

**Medición y pruebas**

- **Fase de diff editable** de `--bench typing`: se añadió en el paso 32, no en el 1. No tiene línea base, porque la v1.14.0 no edita en los diffs.
- **Causas del paso 1** que viven en `App`: su test llegó en el paso que extrae esa lógica, porque `App` no se puede construir en un test.
- El paso 17 se midió con los pasos 18 a 21 ya empezados. Los pasos 22 y 23 van en un solo commit.
- **Tamaño:** los esquemas JSON y los nombres de emoji van comprimidos en el binario, y seis dependencias poco usadas se compilan con `opt-level = "s"`.

**Editor**

- El contexto de marcado lee 320 líneas hacia atrás, no 400: es lo que cabe en el límite de 0,1 ms.
- Al insertar un atributo, `class:list`, `set:*` y `define:vars` de Astro y `style`, `tabIndex`, `key` y `ref` de JSX usan `={}` en lugar de `=""`.
- Un `import` que llega tarde se descarta si el texto de encima cambió mientras tanto.
- Los recuadros de color esperan al resaltado de su línea. Un color en la misma línea que la etiqueta `<style>` no se trata como CSS. El ajuste de línea reserva columnas también para los colores de un comentario.
- Al editarlos en la paleta, `lab()`, `lch()`, `oklab()` y `color()` pasan a `oklch()`. Los `rgb()` y `hsl()` nuevos se escriben con comas.
- El historial de deshacer se comparte por referencia (`Rc`) entre las vistas de un archivo; el texto sigue siendo una copia por vista.

**Diffs**

- Sin barra de reemplazo, pie ni bandeja de problemas dentro de un diff.
- `F12` hacia una definición del mismo archivo se mueve dentro del diff.
- **Stage** escribe el texto tal cual, sin recortar espacios finales. **Discard** en un archivo sin seguimiento lo deja vacío.
- Un cambio que solo afecta al salto de línea final no forma un hunk.
- Con el archivo borrado, el botón **Open file** desactivado dice «The file is not there any more».
- Los diffs se actualizan también tras operaciones de git en otro repositorio.
- Cerrar una de varias vistas de Files de un archivo sin guardar no pregunta: el archivo sigue abierto.

**Markdown, menú y teclas**

- Una imagen flotante solo rodea el texto de su párrafo. `video`, `audio`, `svg` y `math` no se dibujan. Los componentes de MDX se muestran como código.
- En la vista previa de un diff las marcas son por bloque de primer nivel; el lado que no se usa sigue al otro por línea de origen. `F7`, `[` y `]` saltan entre bloques marcados. Un archivo nuevo o borrado muestra solo el lado que existe. No hay búsqueda ni botones de hunk.
- **Sessions** no sale en el menú con `layout.mode: "tabs"`. El menú no se abre en ventanas independientes. **Check for Updates** funciona aunque `updates.check` esté apagado.
- `Alt+Backspace` sustituye al `ESC DEL` que se enviaba a la terminal.
- Los campos de una línea de Settings y del cliente de APIs no ganan selección parcial con teclado. Los que solo aceptan dígitos ignoran el borrado por palabra y por línea.
- **`website/src/config/release.ts`** sigue en 1.14.0 hasta que se publique el tag.

### Comprobación de los criterios

Los marcados «(test)» pasan en la suite. Los demás se comprobaron en Windows, con un perfil aparte:

- **Tipos:** `live_types_in_ts_tsx_jsx_and_astro` pasa con los servidores reales de TypeScript y Astro. Cubre miembros, hover, `F12`, firma, `Ctrl+.`, los alias de `tsconfig.json` y `jsconfig.json`, las partes de un `.astro` y un archivo nuevo que otro ya importaba.
- **Repair:** con TypeScript 7.0.2, la franja lo ofrece y al pulsarlo instala la 6.0.3 con `tsserver.js`. Los errores de tipos salen en el archivo abierto sin reiniciar. Se pulsó en la franja; el botón de Settings usa la misma instalación.
- **Colores:** recuadros y paleta vistos en xlr8 Dark y xlr8 Light, con `ui_scale` de 1,05, 1,5 y 2 en una pantalla al 100 %. En un panel bajo el cuadro de la paleta se encoge para que quepan las barras y el texto.
- **Diffs:** vistos escribir, los colores, la franja del servidor, **Stage**, **Discard** y la pregunta al cerrar sin guardar. Las demás ayudas del punto 70 son el código del editor de Files, y no se probaron una a una dentro de un diff.
- **Menús:** «Move to Trash» y «Delete Permanently» vistos en reposo y señalados.
- **Rendimiento:** tabla y límites en `docs/PERFORMANCE.md`. `--bench perf` y `--bench files` se midieron antes de los últimos arreglos del editor; `--bench typing`, después. El contexto de marcado se aceleró un 27 % tras esas medidas.
- **Tiempos de los analizadores en release:** colores, siempre por debajo de 0,2 ms. Marcado, 0,066 ms como mejor y 0,072 ms de mediana. Su test pasó 37 de 38 veces: la otra dio 0,22 ms con el PC ocupado.
- **Binario:** 46.048.768 B, 211 KiB menos que la v1.14.0, medido antes de ese último ajuste.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| La spec es muy grande y se alarga. | La parte 1 termina con su propia medición en el paso 17 y la app queda usable en cada paso. |
| Dos copias de un archivo se desincronizan y se pierde texto. | Un solo punto aplica los `LineSplice`. Un test con ediciones al azar compara todas las vistas tras cada una, y los builds de desarrollo lo comprueban al guardar. |
| Las columnas del recuadro descolocan cursor y clics. | Una sola función de conversión y tests de ida y vuelta con tabuladores, emojis y ajuste de línea. |
| El autocierre confunde genéricos con etiquetas. | Ante la duda no cierra. Lista de casos en tests y opción para apagarlo. |
| La detección de colores frena el dibujo. | Solo líneas visibles y guardadas. Límite medido de 0,2 ms. |
| Un servidor nuevo cambia el formato de sus respuestas. | Tests con respuestas grabadas y una prueba manual con los servidores reales. |
| Recalcular el diff mueve lo que se está leyendo. | La línea del cursor queda fija y hay un test por vista. |
| Discard pasa de git a una edición y no deja el mismo resultado. | Un test compara el archivo guardado con el de `git apply --reverse`, también con CRLF y sin salto final. |
| El primer arranque de `astro-ls` tarda más de 20 s. | «Loading types…» lo dice y las peticiones pendientes se atienden al terminar. No depende de xlr8 acelerarlo. |
| La memoria de los servidores crece. | Sin cambios en `max_servers`, el apagado por inactividad ni el límite de 1 MB por archivo. |
| Las teclas nuevas quitan un atajo a un programa. | Son acciones configurables y se liberan en `keybindings`. |
| Quitar los iconos esconde paneles que se usaban con un clic. | Conservan sus atajos, visibles en el menú. |
| Un README ajeno hace peticiones a otros servidores. | Como hoy: sin cookies ni credenciales, y con opción para apagarlo. |
| Linux y macOS solo pasan CI. | Las pruebas a mano se añaden a `docs/manual-tests.md` y no se anuncian como probadas. |

---

## Qué **no** entra en esta spec

- Conflictos de 3 vías, stage por línea y edición del índice, commits o stash.
- Índice propio de símbolos y Emmet completo.
- Servidor para `.mdx` y tipos de `.astro` importados desde `.ts`.
- `color-mix()`, colores relativos y variables CSS de otros archivos.
- Reemplazar, bandeja Problems, plegado y ajuste de línea dentro de un diff.
- Limpieza general del código (SPEC 41), extensiones activables (SPEC 42) y optimización de consumo (SPEC 43).

Cada una, si llega, va en su propia spec.
