# kairux-cli

CLI de proyectos de Kairux: el binario `kairux` (`new` / `build` /
`run`). Es un repositorio propio, separado de la librería `kairux`:
se compila, prueba e instala por su cuenta.

Para **usarlo** no necesitas clonar ningún repo: instala el binario
(abajo) y el CLI se encarga de la librería. El layout de repos
hermanos es solo para **desarrollar** Kairux:

```text
../kairux/          librería + hosts de plataforma + pipeline Android
../kairux-cli/      este repo (CLI: binario, templates/ y tests/)
../kairux-ejemplos/ ejemplos y banco de pruebas
../kairux-web/      página oficial (Vue): documentación y generador
```

## Instalación

Requisitos: el toolchain de Rust (modelado con
[rustup](https://www.rustup.rs/)) y `git` en el PATH. El binario
`kairux` queda en `~/.cargo/bin` (Linux/macOS) o
`%USERPROFILE%\.cargo\bin` (Windows), ya en tu PATH si rustup lo configuró.

```bash
# Linux y macOS (terminal)
cargo install --git https://github.com/kairuxdev/kairux-cli.git
```

```powershell
# Windows (PowerShell): el mismo comando
cargo install --git https://github.com/kairuxdev/kairux-cli.git

# Comprueba que quedó bien (en cualquier plataforma)
kairux --help
```

Eso es todo lo que hay que instalar. La primera vez que un comando
necesita la librería (`kairux new`, `build/run android`), el CLI la
descarga solo en su caché de datos (ver «`KAIRUX_ROOT`»): nada de
clonar repos ni cablear rutas a mano.

## Primer proyecto, paso a paso

```bash
# 1. Crea el proyecto (nombre, identificador y plataformas).
#    La primera vez descarga la librería de Kairux automáticamente.
kairux new mi-app --id com.ejemplo.mi_app --platforms android,linux

# 2. Entra en su raíz: todos los comandos se ejecutan desde ahí
cd mi-app

# 3. Ejecuta en desarrollo (hot reload al guardar; Ctrl+C para salir)
kairux run linux       # escritorio del host actual
kairux run android     # teléfono físico (hot reload en vivo en app.rs)

# 4. Compila release sin tocar el dispositivo
kairux build android   # APK firmado en target/android/app.apk
```

Sin argumentos, `kairux new` abre un asistente interactivo en la
terminal (nombre, identificador, descripción, versión y plataformas;
Enter acepta los valores por defecto).

La [página oficial](../kairux-web/README.md) incluye un generador web
con el mismo formulario: valida igual que el CLI y produce este
comando listo para copiar, además de descargar el scaffold base.

## Comandos

### `kairux new <ruta> [opciones]`

Crea el proyecto con su ficha editable `kairux.toml` (schema 2) y
solo los recursos de las plataformas elegidas; nunca sobrescribe un
proyecto existente.

| Opción | Qué hace |
|---|---|
| `--id <id>` | Identificador de paquete (defecto: `org.kairux.<nombre>`). Dos o más segmentos como `com.ejemplo.mi_app`. |
| `--platforms <lista>` | Plataformas con comas: `android`, `linux`, `windows`, `macos`/`mac` (defecto: android + escritorio del host). |
| `--description <texto>` | Descripción de la app; se guarda en `kairux.toml`. |
| `--app-version <X.Y.Z>` | Versión inicial (defecto: `0.0.0`). |

Qué genera (detalle completo en el README de `kairux`, «Qué genera
`kairux new`»): `kairux.toml`, `Cargo.toml`, `lib/main.rs`,
`lib/src/app.rs` (desde `templates/`), el esqueleto `assets/`, y según
plataformas `android/AndroidManifest.xml` + icono, o
`desktop/window.rc`.

### `kairux build <plataforma>`

Compila en release. En Android deja el APK firmado en
`target/android/app.apk` sin tocar el teléfono; en escritorio, el
binario en `target/release/<app>` (solo en un host de esa plataforma,
sin compilación cruzada). Antes de compilar deriva `Cargo.toml` y el
manifiesto Android desde `kairux.toml`: edita solo ese fichero.

### `kairux run <plataforma> [--serial <serial>] [--once]`

Compila en debug y ejecuta, con hot reload al guardar.

| Opción | Qué hace |
|---|---|
| `--serial <serial>` | Serial ADB del teléfono físico (solo Android). Defecto: `$ANDROID_SERIAL` o el único dispositivo autorizado. |
| `--once` | Una sola pasada sin vigilar ficheros. |

En Android instala y abre la app en el teléfono y parchea en vivo los
cambios recargables de `app.rs` (regiones declaradas y literales
`theme.text("…")`); otros cambios piden reiniciar el comando. La
validación móvil es solo en dispositivos físicos, nunca emuladores
(lo refuerzan los scripts `platforms/android/` de la librería).

### Plataformas

`android`, `linux`, `windows`, `macos` (alias `mac`). `ios` se
reconoce como nombre, pero todavía no hay host iOS: `build`/`run ios`
responden con un error explícito. `build`/`run` solo aceptan las
plataformas listadas en `platforms` de `kairux.toml`; los proyectos
antiguos sin esa clave no se restringen.

## `KAIRUX_ROOT`

Identifica el checkout de la librería en tiempo de ejecución (para
las plantillas de `new`, el pipeline Android y la vigilancia de
fuentes):

En tiempo de ejecución el CLI busca el checkout en este orden:

1. `$KAIRUX_ROOT`, si está definido (es exclusivo: si no vale, se avisa).
2. El checkout horneado al compilar (repo `kairux` junto al manifest;
   es el caso del layout de desarrollo con repos hermanos).
3. La caché de datos (`~/.local/share/kairux/kairux` en Linux,
   `~/Library/Application Support/kairux/kairux` en macOS,
   `%LOCALAPPDATA%\kairux\kairux` en Windows).

Si no hay ninguno a la vista, el primer comando que lo necesita lo
descarga solo ahí (`git clone --depth 1` del repo `kairux`): por eso
instalar el binario es todo lo que hace falta. Define `KAIRUX_ROOT`
solo para usar tu propio checkout (por ejemplo, el del layout de
desarrollo) en vez del descargado.

En compilación, la única dependencia de la librería es
`kairux::live_layout` (el parcheo en vivo de `kairux run android`),
declarada por git para que `cargo install --git` funcione sin clones
previos. Para desarrollar contra tu checkout local, sobrescríbela en
`~/.cargo/config.toml`:

```toml
paths = ["/ruta/a/tu/kairux"]
```

La firma de desarrollo Android se gestiona sola (clave y contraseña
fuera del repo, en `~/.config/kairux/`); no hace falta definir
`KAIRUX_ANDROID_KEYSTORE_PASSWORD`.

## Desarrollo

```bash
cargo run -- --help     # ayuda completa del binario
cargo test              # 6 unitarias + 13 de integración (tests/cli.rs)
```

Estructura del repo:

```text
src/main.rs       CLI completo: new / build / run + hot reload
templates/        plantillas de proyecto nuevo (app.rs, main.rs,
                  Cargo.toml.in, AndroidManifest.xml, ic_launcher.xml)
tests/cli.rs      integración: new, sync desde kairux.toml, run android
```

La librería no depende de este repo; el único acoplamiento en código
es `kairux::live_layout` (abajo se explica en Dependencias).

## Dependencias

Este crate depende de `kairux` por git (rama `main`) solo para
`kairux::live_layout` (el parcheo en vivo de `kairux run android`).
El resto es biblioteca estándar de Rust más invocaciones a `cargo`,
`adb` y los scripts `platforms/android/` del checkout de la librería
(detectado o descargado en tiempo de ejecución, ver «`KAIRUX_ROOT`»).

La documentación completa (`new` en detalle, plataformas, firma,
hot reload, limitaciones) está en el README del repo `kairux`
(`../kairux/README.md`), sección «Crear una app con el CLI». La
página oficial del proyecto ([kairux.dev](https://kairux.dev)) vive
en `../kairux-web`.
