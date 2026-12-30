# Continuar Brisa desde una Mac

Guía para retomar el desarrollo en una Mac, tanto para una persona como para una sesión nueva de Claude Code. Escrita desde Windows el 29 de diciembre de 2026: lo marcado con **(sin comprobar)** no se ha probado en una Mac.

## Lo primero que hay que saber

- **Brisa solo funciona en Windows.** En la Mac se edita y se revisa el código; para abrirla o pasar sus pruebas hace falta Windows.
- **La Mac solo recibe lo que está en GitHub.** Si algo quedó sin subir en el PC, no aparecerá al clonar. Mira [Qué hay a medias](#qué-hay-a-medias).
- **El repositorio es público.** Todo lo que se sube lo puede ver cualquiera: ni correos, ni nombres reales, ni rutas personales.
- **No se sube, publica ni envía nada sin que la persona responsable del proyecto lo pida.**

## Qué es

Brisa es una utilidad para Windows: lanzador, limpieza, desinstalador, arranque, privacidad, personalización, tienda de fondos e iconos, actualizaciones y rendimiento. Es un solo `brisa.exe`, sin instalador, escrito en Rust con la interfaz en [Slint](https://slint.dev) y licencia GPL-3.0 o posterior. El [README](../README.md) explica qué hace y qué no hace cada página.

Existe otra Brisa anterior, en C#, en [otro repositorio](https://github.com/deverik159/brisa). Es un proyecto aparte y no se toca desde aquí.

## Cómo está organizado

| Lugar | Qué contiene |
| --- | --- |
| `src/*.rs` | El trabajo de verdad: hablar con Windows, y las reglas de qué se puede tocar. Casi todos los archivos llevan sus pruebas al final. |
| `src/app.rs` y `src/app/*.rs` | Unen cada página con ese trabajo. Lo lento va en hilos aparte. |
| `ui/*.slint` | La interfaz: `main.slint` (ventana y páginas), `gallery.slint` (muestras y tienda), `widgets.slint` (botones y demás piezas), `theme.slint` (colores e idioma). |
| `build.rs` | Compila la interfaz y mete en el `.exe` el icono, la versión y el manifiesto. |
| `.github/workflows/build.yml` | Lo que GitHub comprueba y compila. |

Dentro de `src/`:

| Archivo | Tema |
| --- | --- |
| `main.rs` | Entrada, y los modos en que Brisa se llama a sí misma con permiso de administrador |
| `sys.rs` | Preguntas y peticiones generales a Windows |
| `text.rs` | Idioma, cifras y búsqueda sin acentos |
| `originals.rs` | Copia de los valores originales y acceso al registro |
| `launch.rs` | Lanzador |
| `clean.rs` | Reglas de limpieza |
| `programs.rs`, `leftovers.rs`, `traces.rs`, `holders.rs` | Programas instalados, restos, registros rotos y qué programa usa un archivo |
| `startup.rs`, `privacy.rs`, `perf.rs`, `updates.rs` | Arranque, privacidad, rendimiento y actualizaciones |
| `look.rs`, `desktop.rs`, `art.rs` | Personalizar, cambios en el escritorio y dibujos propios |
| `store.rs`, `store.txt`, `store.png`, `photos.txt` | Tienda, su catálogo y las fotos elegidas |
| `drivers.rs`, `catalog.rs` | Drivers del equipo y los que ofrecen Windows Update y el Catálogo de Microsoft |
| `shots.rs` | Recorrido automático por las pantallas, solo para desarrollo |

Los comentarios del código y los mensajes de los commits van en español; el README, en inglés con un resumen en español.

## Preparar la Mac

1. Herramientas de Apple, que traen `git` y el enlazador que necesita Rust:

   ```sh
   xcode-select --install
   ```

2. Rust 1.95 o posterior, con el [instalador oficial](https://rust-lang.org/tools/install/):

   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```

3. En una terminal nueva, el destino de Windows y el revisor de código:

   ```sh
   rustup target add x86_64-pc-windows-msvc
   rustup component add clippy
   ```

4. El proyecto:

   ```sh
   git clone https://github.com/deverik159/brisa-rs
   cd brisa-rs
   ```

5. Antes del primer commit, usa el correo `noreply` que da GitHub (Settings → Emails), nunca el personal. Sin `--global`, solo afecta a este proyecto:

   ```sh
   git config user.name "TU_USUARIO_DE_GITHUB"
   git config user.email "TU_CORREO_NOREPLY_DE_GITHUB"
   ```

Opcionales: [GitHub CLI](https://cli.github.com) (`gh`) para seguir las compilaciones y descargar borradores, y [Claude Code](https://code.claude.com/docs/en/setup). Clonar no pide cuenta; subir cambios sí, con permiso sobre el repositorio.

## Qué se puede hacer en la Mac

**Editar** cualquier archivo de `src/` y `ui/`.

**Revisar que el código compila para Windows (sin comprobar):**

```sh
cargo check --locked --all-targets --target x86_64-pc-windows-msvc
cargo clippy --locked --all-targets --target x86_64-pc-windows-msvc -- -D warnings
```

Deberían funcionar porque revisan el código sin crear el `.exe`, así que no usan el enlazador de Microsoft. Son lo primero que conviene probar en la Mac. Si fallan antes de llegar al código de Brisa, deja que lo compruebe GitHub Actions y apunta aquí el resultado.

- El `--target` es obligatorio: sin él, Cargo intenta compilar para macOS y falla.
- Usa el destino `msvc`, el mismo que GitHub. Los destinos `gnu` y `gnullvm` piden además una herramienta llamada `dlltool`.
- `--locked` impide que cambie `Cargo.lock`. Quítalo solo al cambiar dependencias o la versión.
- No pases `cargo fmt`: el proyecto no sigue ese formato y reescribiría casi todos los archivos.

## Qué no se puede hacer en la Mac

- **Abrir Brisa**, ni pasar `cargo test` o el recorrido de pantallas: ejecutan código de Windows.
- **Crear el `.exe` de forma normal.** Rust [no da soporte](https://doc.rust-lang.org/rustc/platform-support/windows-msvc.html) a enlazar para `msvc` fuera de Windows. Hay herramientas de terceros, como `cargo-xwin`, pero aquí no se han probado y no hacen falta: lo compila GitHub.

Para eso hay tres caminos:

1. **GitHub Actions**, para revisar el código y pasar las pruebas. No sirve para ver la ventana.
2. **Un PC con Windows**, lo más fiable para probar de verdad.
3. **Una máquina virtual con Windows (sin comprobar).** En una Mac con chip de Apple sería Windows para ARM, que ejecuta programas x64 por emulación. No vale para juzgar rendimiento, temperaturas ni drivers.

En Windows:

```sh
cargo test --locked
cargo run --features shots -- CARPETA
```

El segundo recorre las pantallas y guarda una imagen de cada una. Detrás de la carpeta se puede añadir `restos`, `arranque`, `privacidad`, `aspecto`, `tienda`, `versiones` o `rendimiento`.

No uses `cargo test -- --ignored` sin mirar antes qué incluye: son pruebas sobre el equipo real, y una reinicia el Explorador varias veces.

## Qué hace GitHub Actions

Todo está en [`build.yml`](../.github/workflows/build.yml) y corre en Windows.

| Cuándo | Qué hace |
| --- | --- |
| Al subir a `main` o abrir una pull request | `check`: Clippy sin ningún aviso permitido, y todas las pruebas |
| Al subir una etiqueta `v*` | `check` y, si pasa, `release`: compila, calcula la huella SHA-256, certifica el origen y prepara una versión **en borrador** |

Subir una rama sola **no** activa nada: hay que abrir una pull request, que también es pública. En las primeras compilaciones, `check` tardó entre 5 y 9 minutos, y una etiqueta completa entre 12 y 16.

El camino normal desde la Mac, cuando la persona haya dado el visto bueno para subir:

```sh
git switch -c feat/nombre-del-cambio
git add ARCHIVOS_CAMBIADOS
git commit
git push -u origin feat/nombre-del-cambio
gh pr create
gh pr checks --watch
```

## Cómo se publica una versión

Primero la prueban unos pocos amigos; solo cuando todo funciona se publica para todos. Cada publicación necesita un sí expreso.

1. Cambia `version` en `Cargo.toml` y ejecuta `cargo check --target x86_64-pc-windows-msvc` sin `--locked`, para que `Cargo.lock` recoja el número. Si no coinciden, GitHub falla. Actualiza el README si cambió algo visible.
2. Lleva los cambios a `main` y espera a que `check` pase.
3. Crea y sube la etiqueta con **el mismo número** que `Cargo.toml`; el flujo no comprueba que coincidan:

   ```sh
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```

4. GitHub deja un borrador con `brisa.exe` y `brisa.exe.sha256`. Descárgalo y pruébalo en un Windows:

   ```sh
   gh release download vX.Y.Z --repo deverik159/brisa-rs
   ```

5. Los amigos no ven los borradores: hay que enviarles el archivo. Una versión preliminar también serviría, pero es pública.
6. Con todo probado, revisa las notas y publica el borrador desde la página de versiones de GitHub.

Brisa avisa de versiones nuevas mirando la última publicada; ni los borradores ni las preliminares cuentan. Solo avisa: no descarga ni instala nada.

## Reglas del proyecto

- **Todo texto visible, en español e inglés.** En `ui/`, con `T.t("español", "english")`; en Rust, con parejas `("español", "english")` o `Lang::pick`.
- **Guardar el original antes de cambiar un ajuste**, para devolver justo lo que había. De eso se ocupa `src/originals.rs`. Si la copia no se puede guardar, no se cambia nada.
- **Lo que se borra se pregunta antes.** Los restos de programas van a la papelera. La limpieza sí borra de forma permanente, y por eso solo acepta carpetas que superan `is_safe_root` en `src/clean.rs`.
- **Nunca parchear archivos del sistema** ni cambiar los programas de otros.
- **Nunca apagar ni ofrecer apagar** el antivirus, las actualizaciones, el cortafuegos ni el aviso de administrador.
- **Permiso de administrador solo cuando hace falta**, para ese paso y después de que la persona lo pida.
- **Sin cuentas, anuncios ni telemetría.** Internet, solo en los casos que enumera el README.
- **En la Tienda, solo material con licencia abierta**, con autor y licencia a la vista y huella SHA-256 en los juegos descargables. Nada de iconos de Apple.
- **Rendimiento solo lee.** No instala controladores ni maneja ventiladores.
- **La ventana se dibuja sin tarjeta gráfica** (`renderer-software` en `Cargo.toml`). No lo cambies: con OpenGL se quedaba en blanco en algunos equipos.
- **Las pruebas no tocan los ajustes reales**: usan la rama inventada `sandbox` de `src/originals.rs`.

## Qué hay a medias

Situación del 29 de diciembre de 2026. La última versión publicada es la **0.6.1**, que coincide con `main`.

La **0.7.0** está en GitHub, en la rama `feat/optimizar-y-drivers`, **sin unir a `main` y sin publicar**. Incluye:

- **Tienda:** fotos ya elegidas para cada tema (`src/photos.txt`), porque el buscador de Wikimedia Commons falla a ratos, y reintento de las miniaturas que no llegan.
- **Optimizar:** pestaña nueva junto a Privacidad (`src/privacy.rs`), con animaciones, programas en segundo plano, servicios y otros ajustes.
- **Drivers:** los del equipo y los más nuevos que ofrecen Windows Update y el Catálogo de Microsoft (`src/drivers.rs`, `src/catalog.rs` y `src/app/drivers.rs`).

Falta:

- Probar de verdad la instalación de un driver y el apagado de servicios.
- Que los amigos prueben la 0.7.0 y cuenten qué falla.
- Abrir la pull request para que GitHub la compruebe, unirla a `main` y, solo entonces, publicar.

Para continuar con ella después de clonar:

```sh
git fetch
git switch feat/optimizar-y-drivers
```

Si la rama ya no existe, mira si `main` tiene `src/drivers.rs`: entonces el trabajo ya está unido.

## Para una sesión nueva de Claude Code

1. Lee esta guía, el `README.md` y `Cargo.toml`. La memoria de las sesiones del PC no viaja con el repositorio: lo que haga falta recordar debe estar aquí.
2. Comprueba con `git status`, `git log` y los comandos de arriba en qué punto está la 0.7.0. Si no la encuentras, dilo y no la rehagas desde cero.
3. Prueba `cargo check` para Windows y corrige en esta guía lo que figura como sin comprobar.
4. No digas que algo funciona porque compila. Si nadie lo ha abierto en Windows, dilo.
5. Habla en español y pregunta antes de subir, publicar o responder a alguien.
6. Al terminar, actualiza [Qué hay a medias](#qué-hay-a-medias).
