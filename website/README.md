<div align="center">

# xlr8

### Landing page y documentación oficial de xlr8 — la terminal todo en uno, acelerada por GPU y escrita en Rust

<img src="public/preview.png" alt="Vista previa del sitio oficial de xlr8" width="100%" />

[![Website CI](https://github.com/iangelmanuel/xlr8/actions/workflows/website-ci.yml/badge.svg?branch=main)](https://github.com/iangelmanuel/xlr8/actions/workflows/website-ci.yml)
[![Astro](https://img.shields.io/badge/Astro-7-BC52EE?logo=astro&logoColor=white)](https://astro.build/)
[![Tailwind CSS](https://img.shields.io/badge/Tailwind_CSS-4-38B2AC?logo=tailwindcss&logoColor=white)](https://tailwindcss.com/)
[![TypeScript](https://img.shields.io/badge/TypeScript-6-3178C6?logo=typescript&logoColor=white)](https://www.typescriptlang.org/)
[![Licencia MIT](https://img.shields.io/badge/c%C3%B3digo-MIT-000000)](LICENSE)

[**Ver el sitio**](https://xlr8-terminal-website.vercel.app) &nbsp;•&nbsp;
[**Repositorio de xlr8**](https://github.com/iangelmanuel/xlr8) &nbsp;•&nbsp;
[**Changelog**](CHANGELOG.md) &nbsp;•&nbsp;
[**Guía de contribución**](CONTRIBUTING.md)

<br />

</div>

---

## Qué es

Es el sitio web oficial de [**xlr8**](https://github.com/iangelmanuel/xlr8): la
landing page del producto y su documentación, publicados como sitio estático.
Presenta qué resuelve **xlr8** —bloques de comandos, editor multilínea, git,
explorador de archivos, navegador integrado y estadísticas de uso de agentes de
IA en una sola app local— y concentra las guías de instalación, configuración y
uso diario.

- **Arquitectura modular por features**: `src/features/landingpage/` y
  `src/features/documentation/` encapsulan su propia lógica, datos y vistas.
  Dentro de cada feature, `components/` solo se importa en `sections/` y solo
  `sections/` entra en `src/pages/`, dejando cada página como una lista limpia
  de secciones.
- **Utilidades globales de cliente**: `src/libs/` centraliza helpers ligeros
  para el DOM (`$`, `$opt`, `$$`, eventos y observers), portapapeles
  (`copyToClipboard`) y almacenamiento local (`storage.ts`), evitando llamadas
  directas a `document.querySelector` en archivos `.astro`.
- **Una sola fuente de identidad y SEO**: `src/config/site.ts` (`SITE`)
  concentra metadatos, enlaces, Open Graph, JSON-LD, `manifest.webmanifest`,
  `robots.txt` y `sitemap.xml`.
- **Sitio 100 % estático**: generado en build time con Astro, sin backend propio
  y listo para desplegar en Vercel o cualquier CDN estático.

## Stack

Construido con [Astro](https://astro.build/) en modo `output: "static"` y
[TypeScript](https://www.typescriptlang.org/) en modo estricto. Los estilos usan
[Tailwind CSS](https://tailwindcss.com/) 4 vía `@tailwindcss/vite`, el formato
corre con [Prettier](https://prettier.io/) (con plugins para Astro, orden de
imports y clases de Tailwind) y la calidad de código con
[ESLint](https://eslint.org/) en configuración plana (`eslint.config.mjs`).

## Empezar

Requisitos:

- **Node.js** ≥ 22.23.4 (ver [`.nvmrc`](.nvmrc))
- **pnpm** ≥ 12.0.0 (el repo fija `pnpm@12.18.0` vía `packageManager`)

```bash
git clone https://github.com/iangelmanuel/xlr8.git
cd xlr8/website
cp .env.example .env
pnpm install
pnpm dev
```

El sitio queda disponible en `http://localhost:4321`.

| Comando               | Qué hace                                  |
| --------------------- | ----------------------------------------- |
| `pnpm dev`            | Servidor de desarrollo                    |
| `pnpm build`          | Build de producción (estático) en `dist/` |
| `pnpm preview`        | Sirve el build de producción localmente   |
| `pnpm sync`           | Sincroniza los tipos generados de Astro   |
| `pnpm check`          | `astro check`: tipos y archivos `.astro`  |
| `pnpm eslint`         | Lint sobre todo el proyecto               |
| `pnpm prettier`       | Formatea el código                        |
| `pnpm prettier:check` | Verifica el formateo sin escribir         |

CI (`../.github/workflows/website-ci.yml`) corre `check`, `eslint` y
`prettier:check` en paralelo, y luego `build`, en cada push y pull request a
`main`.

## Estructura

```text
website/
├── public/                   Favicons, brand/logo.png y opengraph-image.png
│   ├── brands/               Logos oficiales de herramientas (Claude, Codex, pnpm, PowerShell)
│   └── file-icons/           Iconos de archivos y carpetas de xlr8 (variantes clara y oscura)
├── src/
│   ├── components/seo/       BaseHead.astro y JsonLd.astro
│   ├── config/site.ts        SITE: identidad, enlaces y configuración SEO
│   ├── features/
│   │   ├── documentation/    components/ y sections/ de la documentación
│   │   └── landingpage/      components/ y sections/ de la landing page
│   │       └── components/terminal-demo/  Demo interactiva de xlr8 (mosaico, Source Control, agentes)
│   ├── layouts/Layout.astro  Layout raíz, metadatos y JSON-LD
│   ├── libs/                 dom.ts, clipboard.ts, storage.ts y seo.ts
│   ├── pages/                Rutas públicas, manifest, robots.txt y sitemap.xml
│   └── styles/global.css     Entrada global de Tailwind CSS 4
├── AGENTS.md                 Convenciones de arquitectura y desarrollo
├── astro.config.mjs          Configuración de Astro y Tailwind
├── eslint.config.mjs         Configuración plana de ESLint
└── tsconfig.json             TypeScript estricto y alias @/*
```

## Documentación

| Documento                                  | Contenido                                       |
| ------------------------------------------ | ----------------------------------------------- |
| [`AGENTS.md`](AGENTS.md)                   | Arquitectura por features, `src/libs/` y reglas |
| [`CHANGELOG.md`](CHANGELOG.md)             | Historial de versiones                          |
| [`CONTRIBUTING.md`](CONTRIBUTING.md)       | Cómo contribuir y validaciones locales          |
| [`SECURITY.md`](SECURITY.md)               | Política de seguridad y reporte de fallos       |
| [`LICENSE-CONTENT.md`](LICENSE-CONTENT.md) | Condiciones de uso de textos y marca            |

## Licencias

- Código: [MIT](LICENSE).
- Contenido editorial y marca de **xlr8**: ver [LICENSE-CONTENT.md](LICENSE-CONTENT.md).
- Marcas y logotipos de terceros: conservan sus respectivas licencias.

## Autor

**Angel De La Torre** — Angel DM

- GitHub: [@iangelmanuel](https://github.com/iangelmanuel)
- LinkedIn: [@iangelmanuel](https://www.linkedin.com/in/iangelmanuel)
- X: [@iangelmanuel](https://x.com/iangelmanuel)
- Website: [angeldm.dev](https://angeldm.dev)

---

<div align="center">

Si te sirvió algo de este repo, deja una estrella ⭐

Hecho por [Angel DM](https://angeldm.dev)

</div>
