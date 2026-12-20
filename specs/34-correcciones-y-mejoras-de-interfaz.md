# SPEC 34 — Correcciones y mejoras de interfaz

> **Estado:** Implementado
> **Depende de:** SPEC 18 (editor y Files), SPEC 19 (linter), SPEC 27 (personalización), SPEC 31 (menús), SPEC 32 (panel de proyecto)
> **Fecha:** 2026-12-20
> **Versión:** v1.10.0
> **Objetivo:** Corregir lo observado al usar la v1.9.0 y dejar la interfaz más limpia, con un solo lenguaje de iconos, colores y menús.

Spec escrita después de implementar, a petición del autor, como registro de lo hecho. Empezó como v1.9.1; tras la revisión, con los puntos 24 a 29, se publica como v1.10.0. La búsqueda en el proyecto, los splits y las utilidades pasan a la [SPEC 35](35-busqueda-splits-y-utilidades.md).

---

## Alcance

### Terminal

1. **Colores de los programas:** el texto por defecto de las terminales tiene su propio color (`terminal_foreground` en los temas; `#cccccc` en xlr8 Dark, como Windows Terminal) y ya no toma el blanco de la interfaz. El texto por defecto en negrita es más claro. xlr8 responde a las consultas de color `OSC 4/10/11`.

### Sesiones y paneles

2. **Pestañas superiores:** con el panel Sessions cerrado se ven las terminales de todos los grupos, cada grupo tras su nombre. Con un solo grupo no hay nombre. Son algo más pequeñas.
3. **Archivos bajo su terminal:** Sessions solo lista terminales. Los archivos, diffs, endpoints y la salida de git cuelgan de una, en una lista plegable con guías. Van bajo la terminal cuya carpeta contiene el archivo (la más profunda); si ninguna lo contiene, bajo la que lo abrió.
4. **Cabeceras:** clic derecho en la cabecera de un panel para moverlo, cerrarlo, abrirlo en una ventana o unirlo. Solo quedan a la vista los botones que crean algo. Los paneles tienen un ancho mínimo en el que caben sus iconos.
5. **Merge panels / Split panels:** las herramientas pasan al panel Sessions como pestañas con icono, y vuelven al suyo.
6. **Pestañas del panel de herramientas:** siempre iconos, sin texto ni botón de ventana nueva. Project tiene `Ctrl+Shift+J` y API `Ctrl+Shift+A` (`Cmd` en macOS).
7. **`Ctrl+B`** y los atajos de los paneles funcionan con el foco en cualquier campo, en un archivo, en Settings o en una página web, y una pulsación larga cuenta una vez. Solo `tmux`, `byobu`, `vim`, `nvim`, `vi`, `less`, `man` y `more` a pantalla completa conservan `Ctrl+B`.

### Editor

8. **Word wrap** (`code_editor.word_wrap`, apagado; `Alt+Z`): corta tras una palabra y conserva la sangría.
9. **Selección con el ratón** más allá del borde: la vista se desplaza en los dos ejes mientras se mantiene el botón.
10. **Markdown:** negrita, cursiva, tachado, código, enlaces, citas, listas, tablas y vallas tienen color.
11. **Problemas junto al código** (`code_editor.inline_diagnostics`, encendido): la línea se tiñe y muestra el mensaje más grave. Los problemas de los servidores de lenguaje también se subrayan.
12. **`.env` tapados** (`project.hide_env_values`, encendido): todos menos los de ejemplo se abren con puntos en lugar de valores. El ojo o `Ctrl+V` los muestran; el ojo o `Ctrl+Shift+V` los tapan. Tapado, el archivo no se edita, copia ni busca. Los puntos son siempre ocho y sin color, para no delatar la longitud ni el tipo.

### Proyecto

13. **Secciones más limpias:** sin mayúsculas, con aire entre ellas y los botones de cada fila solo bajo el puntero.
14. **Añadir una variable** que falta o está vacía: diálogo con el valor oculto y el interruptor **Wrap in quotes** (`project.env_quotes`, encendido). Pegar `CLAVE=valor` toma solo el valor. Nunca sobrescribe un valor, y el resto del archivo no cambia.
15. **Alerts** (`project.alerts`, encendido), con un número rojo en el icono de Project:

    | Alerta | Nivel | Acción |
    | --- | --- | --- |
    | `.env` o clave privada en git | Error | Copia `git rm --cached` |
    | Archivos con conflictos | Error | Abre el primero |
    | Errores en los archivos abiertos | Error | Abre el archivo |
    | `.env` sin ignorar | Aviso | Lo añade a `.gitignore` |
    | Posible token o clave en un archivo de git | Aviso | Abre el archivo |
    | Variables que faltan | Aviso | Abre el `.env` |

### Aspecto

16. **Iconos de archivos:** los de [Symbols](https://github.com/miguelsolorio/vscode-symbols) (MIT), con guías de árbol en el color del borde en Files y en API.
17. **Iconos de la interfaz:** Lucide con trazo de 1,5 en lugar de 2 y tamaño de 16 en lugar de 18 (`scripts/icons.py`). Nuevos: crear archivo y carpeta, plegar, recargar, maximizar y restaurar, descartar, detener, más acciones, grupo nuevo, Files y Project.
18. **Textos de ayuda** en todos los botones que solo son un icono, con su atajo si lo tienen.
19. **Sin bordes grises:** solo los conservan los marcos de las ventanas, las guías de los árboles, las líneas de un documento Markdown y la que separa la terminal de su campo de entrada. Settings y Stats llevan un marco alrededor de toda la vista.
20. **Colores:** en xlr8 Dark, negro `#000000` para barras y paneles y un solo gris `#0e0e0e` para lo seleccionado, los campos y los menús. xlr8 Light usa los equivalentes claros.
21. **Acciones destructivas:** blanco sobre una franja roja en todos los menús; sus iconos se vuelven rojos bajo el puntero.
22. **Tamaños por zona:** `layout.sessions_zoom`, `tools_zoom` y `content_zoom` (0,7 a 1,6), y `layout.tools_width`.
23. **Transparencia:** `appearance.opacity` (0,3 a 1) y `appearance.backdrop` (`none`, `blur`, `mica`) en Settings › Customize. El texto queda opaco.

### Tras la revisión

24. **Plegar los archivos de una terminal:** el botón ya no parpadea; la fila reserva el sitio del botón de cerrar.
25. **Barras de desplazamiento:** el mismo ancho (4 px) al desplazarse y bajo el puntero.
26. **Tirador para redimensionar:** una línea fina gris con una barrita de tres rayas, igual en paneles, terminales, navegador, grafo, problemas y API.
27. **Menús y diálogos** desaparecen en el fotograma siguiente al cerrarse.
28. **Remote en el teléfono:** mismo diseño e iconos que el escritorio. Barra del terminal con botones de 44 px y el resto en **More**; `⇧Tab` en la barra de teclas; las flechas se repiten al mantenerlas; un toque fuera cierra los menús; los `.env` se abren tapados. El protocolo no cambia.
29. **Iconos de archivos de la web:** los mismos del escritorio (`scripts/file_icons.py --web`).

**Rendimiento:** sin dependencias de Rust nuevas. Con `opacity: 1` la superficie sigue siendo opaca y no se crea nada más. Las alertas corren en su propio hilo (`project-alerts`), que termina tras 5 s sin trabajo, y solo tras un cambio: como mucho una vez cada 10 s. El salto de línea solo guarda las líneas que no caben.

## Límites conocidos

- El fondo translúcido necesita un controlador de GPU que componga la ventana; si no, queda opaco. Probado en Windows con Vulkan (NVIDIA); falta probarlo en Linux y macOS.
- En las capturas automáticas, `blur` salió como un gris liso en lugar del escritorio desenfocado. Falta confirmarlo a la vista.
- El **diff** de un `.env` que está en git muestra sus valores.
- Las alertas de secretos reconocen formatos conocidos (AWS, GitHub, OpenAI, Anthropic, Stripe, Slack, Google y claves PEM), no cualquier secreto.
- `Ctrl+Shift+J` y `Ctrl+Shift+A` ya no llegan a los programas de la terminal.

## Decisiones

- **Sí:** agrupar los archivos por carpeta y no por grupo: un grupo puede tener terminales en proyectos distintos.
- **Sí:** con los valores a la vista, `Ctrl+V` pega: taparlos también con esa tecla impediría pegar en un `.env`.
- **No:** ejecutar `git rm --cached` desde la alerta: cambia el índice del usuario, así que se copia el comando.
- **No:** el desenfoque por `SetWindowCompositionAttribute`: API no documentada y la ventana quedaba en negro.
