export interface FeaturePillar {
  id: string
  title: string
  summary: string
  details: string[]
  shortcut?: string
  meta: string
}

export const HOW_IT_WORKS_PILLARS: FeaturePillar[] = [
  {
    id: "blocks",
    title: "Bloques de comandos y editor multilínea",
    summary:
      "Cada comando ejecutado en PowerShell, Bash, Zsh o Fish se agrupa en un bloque navegable con directorio, rama git, hora, duración y código de salida. El editor multilínea se aparta automáticamente al abrir TUIs como vim, htop o Claude Code.",
    details: [
      "Scroll virtual O(log N) sin duplicación de celdas incluso en bloques de 100,000 líneas",
      "Sugerencias ghost-text basadas en historial por frecencia y proyecto git, 100 % local",
      "Completado estilo Zsh con Tab para ejecutables, ramas git, scripts pnpm/npm y cargo",
      "Perfiles SSH con los mismos bloques en el servidor, sin tocar sus dotfiles",
      "Cliente SQL para SQLite y PostgreSQL, sin coste hasta que lo abres"
    ],
    shortcut: "Ctrl+↑ / ↓",
    meta: "OSC 133 · OSC 633 · Sin tocar tus dotfiles"
  },
  {
    id: "panels",
    title: "Sessions, Files y Changes en el mismo lienzo",
    summary:
      "Abre los paneles laterales juntos o por separado, muévelos a la izquierda o a la derecha y hazlos flotar cuando quieras. Explora repositorios de hasta 50,000 rutas respetando .gitignore y revisa diffs sin salir de la terminal.",
    details: [
      "Visor de código de solo lectura con ~200 gramáticas de resaltado usando tu tema activo",
      "Diffs inline o lado a lado con palabras modificadas y navegación por hunks (F7)",
      "Abre cualquier archivo en la línea exacta en VS Code, Cursor, Zed, Neovim o Helix"
    ],
    shortcut: "Ctrl+Shift+E / G",
    meta: "syntect · two-face · similar"
  },
  {
    id: "browser",
    title: "Navegador integrado para tu localhost",
    summary:
      "Previsualiza tus servidores locales acoplados junto a la terminal o en ventana flotante. xlr8 detecta puertos activos en tus pestañas y recarga automáticamente cuando el servidor reinicia.",
    details: [
      "Escaneo automático de localhost, 127.0.0.1 y 0.0.0.0 sin penalizar el throughput",
      "Viewports móvil/tablet, zoom, badge de errores de consola y DevTools con F12",
      "Usa el WebView nativo del sistema (WebView2 / WKWebView / WebKitGTK): cero carga si está cerrado"
    ],
    shortcut: "Ctrl+Shift+B",
    meta: "wry · 0 MB de Chromium empaquetado"
  },
  {
    id: "ai-stats",
    title: "Diseñada para agentes de IA y métricas reales",
    summary:
      "Ejecuta Claude Code, Codex CLI, Gemini CLI y OpenCode de forma nativa con protocolo de teclado Kitty (Shift+Enter) y arte TUI sin cortes. La vista Stats lee los logs locales para mostrarte uso real.",
    details: [
      "Tokens consumidos, costo estimado, tiempo activo y prompts enviados por agente y modelo",
      "Mapa anual de actividad, comandos más lentos, tasa de éxito y directorios frecuentes",
      "Cada sesión muestra el logo oficial de la herramienta o shell que corre en ella"
    ],
    shortcut: "Top bar · Stats",
    meta: "history.json · stats.json · ai_usage.json"
  },
  {
    id: "sessions",
    title: "Sesiones persistentes y cierre seguro",
    summary:
      "Al reabrir xlr8 recuperas tu ventana, paneles, pestañas, perfiles, archivos abiertos y la salida previa con colores y bloques bajo una banda de sesión restaurada.",
    details: [
      "Guardado incremental fuera del hilo de UI (máximo 10 s de pérdida ante un corte)",
      "Al cerrar envía Ctrl+C de forma segura a los procesos activos antes de finalizar",
      "Notificaciones de escritorio para comandos largos (>10 s) y secuencias OSC 9 / 777"
    ],
    shortcut: "Ctrl+B",
    meta: "2.53 ms snapshot incremental"
  },
  {
    id: "rendering",
    title: "Arte TUI sin cortes y configuración en vivo",
    summary:
      "Caracteres box-drawing, bloques, mosaicos, Braille y Powerline se dibujan por código en GPU al tamaño exacto de celda para que los logos y gráficos TUI nunca tengan huecos a ningún escalado.",
    details: [
      "10 temas integrados (xlr8 Dark/Light, Catppuccin, Dracula, Nord, Gruvbox, Tokyo Night)",
      "Centro de ajustes visual (Ctrl+,) y edición directa de config.json con hot-reload en <45 ms",
      "Exporta e importa toda tu configuración y temas en un solo archivo"
    ],
    shortcut: "Ctrl+,",
    meta: "wgpu · SDF instanciado · DPI preciso"
  }
]

export interface CrateEntry {
  name: string
  version: string
  layer: "Render GPU" | "Terminal & PTY" | "Archivos & Diff" | "Sistema & UX"
  role: string
  url: string
}

export const RUST_CRATES: CrateEntry[] = [
  {
    name: "wgpu",
    version: "25",
    layer: "Render GPU",
    role: "Motor gráfico Vulkan / DX12 / Metal. Dibuja glifos, bloques y el toolkit SDF instanciado en un solo pase.",
    url: "https://crates.io/crates/wgpu"
  },
  {
    name: "winit",
    version: "0.30",
    layer: "Sistema & UX",
    role: "Ventana nativa, bucle de eventos sin polling y teclado completo (protocolo Kitty + win32-input-mode).",
    url: "https://crates.io/crates/winit"
  },
  {
    name: "alacritty_terminal",
    version: "0.26",
    layer: "Terminal & PTY",
    role: "Parser VT probado en batalla y grilla de celdas compartida sin duplicación con los bloques.",
    url: "https://crates.io/crates/alacritty_terminal"
  },
  {
    name: "cosmic-text + swash",
    version: "0.14",
    layer: "Render GPU",
    role: "Shaping tipográfico, fallback de Nerd Fonts, caracteres CJK y rasterización de alta nitidez.",
    url: "https://crates.io/crates/cosmic-text"
  },
  {
    name: "etagere",
    version: "0.2",
    layer: "Render GPU",
    role: "Empaquetado compacto del atlas de glifos y logos vectoriales en textura de GPU.",
    url: "https://crates.io/crates/etagere"
  },
  {
    name: "portable-pty",
    version: "0.9",
    layer: "Terminal & PTY",
    role: "Abstracción multiplataforma sobre ConPTY en Windows y PTY Unix en Linux y macOS.",
    url: "https://crates.io/crates/portable-pty"
  },
  {
    name: "syntect + two-face",
    version: "5.3",
    layer: "Archivos & Diff",
    role: "Resaltado de sintaxis puro en Rust con cerca de 200 gramáticas para el visor de archivos.",
    url: "https://crates.io/crates/syntect"
  },
  {
    name: "similar + ignore",
    version: "3.2",
    layer: "Archivos & Diff",
    role: "Cálculo de diffs por palabra/línea y recorrido de repositorios respetando .gitignore.",
    url: "https://crates.io/crates/similar"
  },
  {
    name: "wry",
    version: "0.57",
    layer: "Sistema & UX",
    role: "Navegador integrado opcional sobre WebView2, WKWebView o WebKitGTK del sistema.",
    url: "https://crates.io/crates/wry"
  },
  {
    name: "notify + schemars",
    version: "8.2",
    layer: "Sistema & UX",
    role: "Hot-reload instantáneo de config.json y temas, con JSON Schema para autocompletado.",
    url: "https://crates.io/crates/notify"
  },
  {
    name: "memchr",
    version: "2.8",
    layer: "Terminal & PTY",
    role: "Escaneo SIMD de marcas OSC 133/633/7 y puertos locales en lecturas de 64 KB.",
    url: "https://crates.io/crates/memchr"
  },
  {
    name: "arboard + rfd",
    version: "3.7",
    layer: "Sistema & UX",
    role: "Portapapeles multiplataforma y diálogos nativos de archivo sin dependencias pesadas.",
    url: "https://crates.io/crates/arboard"
  }
]

export const COMPARISON_ROWS = [
  {
    aspect: "Arquitectura",
    classic: "Terminal + editor + navegador + scripts separados",
    xlr8: "Una sola app nativa en Rust con paneles acoplables y flotantes"
  },
  {
    aspect: "Consumo en reposo",
    classic: "Apps Electron consumen cientos de MB y despiertan la CPU",
    xlr8: "0.0 ms de CPU en reposo y binario release de ~13.8 MB"
  },
  {
    aspect: "Comandos y salidas",
    classic: "Flujo plano difícil de copiar o navegar en salidas largas",
    xlr8: "Bloques navegables con estado, tiempo, copia rápida y scroll O(log N)"
  },
  {
    aspect: "Agentes de IA (CLI)",
    classic: "TUI cortados, sin Shift+Enter y sin visibilidad de uso",
    xlr8: "Arte TUI sin cortes, protocolo Kitty y vista Stats de tokens/costo local"
  },
  {
    aspect: "Privacidad y red",
    classic: "Cuentas obligatorias, telemetría o historial en la nube",
    xlr8: "100 % local, código MIT, sin cuentas ni llamadas ocultas a red"
  }
] as const
