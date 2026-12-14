use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    time::{Duration, SystemTime},
};

const HELP: &str = "\
Kairux

  kairux new <ruta> [--id <identificador>] [--platforms <lista>]
                [--description <texto>] [--app-version <X.Y.Z>]
  kairux new                  Interactivo (terminal): pide nombre del
                              proyecto, identificador y plataformas.
  kairux build <plataforma>
  kairux run <plataforma> [--serial <serial-adb>] [--once] [--backend auto|cpu|gpu]

Plataformas: android, linux, ios, windows, macos (alias: mac).

Ejecuta los comandos desde la raíz de la app. Para elegir un teléfono
Android, usa --serial o ANDROID_SERIAL. Si no hay un checkout de Kairux
a la vista, el CLI lo descarga solo la primera vez; define KAIRUX_ROOT
para usar el tuyo.

  build android   Empaquetado release: APK firmado (target/android/app.apk)
                  sin tocar el teléfono.
  build linux|windows|macos
                  Binario de escritorio release (target/release/<app>),
                  solo en un host de esa plataforma (sin compilación cruzada).
  run android     Desarrollo (hot reload): debug, firma con la clave de
                  desarrollo local, instala y abre en el teléfono físico y
                  actualiza en vivo vistas declaradas en app.rs (Ctrl+C).
                  --backend gpu selecciona el backend Vulkan experimental
                  en el teléfono (propiedad debug.kairux.backend); cpu y
                  auto (defecto) usan el software propio. La feature
                  `vulkan` del crate kairux ya viene en el host Android.
  run linux|windows|macos
                  Desarrollo (hot reload): compila en debug y ejecuta la
                  app de escritorio, recargando al guardar (Ctrl+C).
                  --once hace una sola pasada sin vigilar.
  ios             Pendiente: aún no existe host iOS.

`kairux new` genera la configuración base del proyecto en `kairux.toml`
(nombre, identificador y plataformas habilitadas) y solo crea los recursos
de las plataformas indicadas con `--platforms android,linux,...`
(defecto: android + la plataforma de escritorio de este host). Después,
`build`/`run` solo aceptan plataformas habilitadas en `kairux.toml`;
edita su clave `platforms` para habilitar más (añadiendo antes sus
recursos si faltan). Los proyectos antiguos sin `kairux.toml` no se
restringen.

La firma de desarrollo Android se gestiona sola (clave y contraseña fuera
del repo, en ~/.config/kairux/); no hace falta definir
KAIRUX_ANDROID_KEYSTORE_PASSWORD.";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("kairux: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[OsString]) -> io::Result<ExitCode> {
    match args {
        [] => println!("{HELP}"),
        [help] if help == "--help" || help == "-h" || help == "help" => println!("{HELP}"),
        [command] if command == "new" => {
            return interactive_new();
        }
        [command, path, rest @ ..] if command == "new" => {
            let options = parse_new_args(rest)?;
            new_project(Path::new(path), options)?;
        }
        [command, platform] if command == "build" => {
            let platform = Platform::parse(platform)?;
            return build_platform(platform);
        }
        [command, platform, rest @ ..] if command == "run" => {
            let platform = Platform::parse(platform)?;
            let (serial, once, backend) = parse_run_args(rest)?;
            return run_platform(platform, serial, once, backend);
        }
        _ => return Err(invalid(format!("comando inválido\n\n{HELP}"))),
    }
    Ok(ExitCode::SUCCESS)
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

// Repo de la librería: `sdk_root` lo descarga la primera vez que un
// comando lo necesita y no encuentra ningún checkout a la vista.
const SDK_REPO_URL: &str = "https://github.com/kairuxdev/kairux.git";
const SDK_VERSION: &str = "0.0.2";
const SDK_REV: &str = "b752fb280fab3b224c0e4d5d4df6532d5414070c";

fn is_sdk_root(root: &Path) -> bool {
    root.join("platforms/android/build.sh").is_file() && root.join("Cargo.toml").is_file()
}

// Directorio de datos por SO (local: XDG o ~/.local/share, macOS:
// ~/Library/Application Support, Windows: %LOCALAPPDATA%), donde vive el
// checkout descargado automáticamente.
fn sdk_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    if let Some(local) = env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(local).join("kairux"));
    }
    if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("kairux"));
    }
    let home = PathBuf::from(env::var_os("HOME")?);
    #[cfg(target_os = "macos")]
    {
        Some(
            home.join("Library")
                .join("Application Support")
                .join("kairux"),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        Some(home.join(".local").join("share").join("kairux"))
    }
}

// Candidatos a checkout de Kairux, en orden: KAIRUX_ROOT (modo local
// explícito), el repo `kairux` junto a este manifest (para comandos de
// desarrollo del CLI), su padre y la caché de datos.
fn sdk_candidates(
    manifest_dir: &Path,
    env_root: Option<PathBuf>,
    cache_root: Option<PathBuf>,
) -> Vec<PathBuf> {
    if let Some(env_root) = env_root {
        return vec![env_root];
    }
    let mut candidates = Vec::new();
    if let Some(parent) = manifest_dir.parent() {
        candidates.push(parent.join("kairux"));
        candidates.push(parent.to_path_buf());
    } else {
        candidates.push(manifest_dir.to_path_buf());
    }
    if let Some(cache_root) = cache_root {
        candidates.push(cache_root);
    }
    candidates
}

fn sdk_root() -> io::Result<PathBuf> {
    let env_root = env::var_os("KAIRUX_ROOT").map(PathBuf::from);
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cache_root = sdk_data_dir().map(|dir| dir.join("kairux"));
    for candidate in sdk_candidates(&manifest_dir, env_root.clone(), cache_root.clone()) {
        if is_sdk_root(&candidate) {
            return candidate.canonicalize().map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("no se encuentra Kairux en {}: {error}", candidate.display()),
                )
            });
        }
    }
    // KAIRUX_ROOT explícito pero inválido: se avisa, no se descarga nada.
    if let Some(root) = &env_root {
        return Err(match root.canonicalize() {
            Err(error) => io::Error::new(
                error.kind(),
                format!("no se encuentra Kairux en {}: {error}", root.display()),
            ),
            Ok(_) => invalid(format!(
                "KAIRUX_ROOT debe apuntar a un checkout de Kairux: {}",
                root.display()
            )),
        });
    }
    // Sin checkout a la vista: descargar la librería una vez en la caché
    // de datos, para que instalar el CLI sea todo lo que haya que hacer.
    let Some(cache) = cache_root else {
        return Err(invalid(
            "no se encuentra un checkout de Kairux y no se puede determinar dónde descargarlo: define KAIRUX_ROOT con la ruta a un checkout",
        ));
    };
    if cache.exists() {
        return Err(invalid(format!(
            "la caché de Kairux en {} no es un checkout válido: defina KAIRUX_ROOT o borre esa carpeta",
            cache.display()
        )));
    }
    if let Some(parent) = cache.parent() {
        fs::create_dir_all(parent)?;
    }
    eprintln!(
        "kairux: descargando la librería de Kairux por primera vez en {}",
        cache.display()
    );
    let status = Command::new("git")
        .args(["clone", "--depth", "1", SDK_REPO_URL])
        .arg(&cache)
        .status()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("hace falta git para descargar la librería de Kairux ({SDK_REPO_URL}) la primera vez: {error}. Instala git o define KAIRUX_ROOT con un checkout local."),
            )
        })?;
    if !status.success() {
        let _ = fs::remove_dir_all(&cache);
        return Err(invalid(format!(
            "no se pudo descargar la librería de Kairux desde {SDK_REPO_URL}; revisa tu conexión o define KAIRUX_ROOT con un checkout local"
        )));
    }
    if !is_sdk_root(&cache) {
        return Err(invalid(format!(
            "la descarga en {} no contiene un checkout de Kairux válido",
            cache.display()
        )));
    }
    cache.canonicalize().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("no se encuentra Kairux en {}: {error}", cache.display()),
        )
    })
}

const PLATFORM_OPTIONS: [Platform; 5] = [
    Platform::Android,
    Platform::Linux,
    Platform::Ios,
    Platform::Windows,
    Platform::Macos,
];

fn prompt_line(label: &str) -> io::Result<String> {
    print!("{label}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Interpreta la selección interactiva de plataformas: números de la
/// lista (`1`), nombres (`android`, alias `mac`) o mezcla, separados por
/// comas o espacios. Vacío = valores predeterminados.
fn parse_platform_selection(input: &str, defaults: &[Platform]) -> io::Result<Vec<Platform>> {
    if input.trim().is_empty() {
        return Ok(defaults.to_vec());
    }
    let mut selected = Vec::new();
    for token in input.split(|c: char| c == ',' || c.is_whitespace()) {
        if token.is_empty() {
            continue;
        }
        let platform = if let Ok(number) = token.parse::<usize>() {
            PLATFORM_OPTIONS
                .get(number.wrapping_sub(1))
                .copied()
                .ok_or_else(|| {
                    invalid(format!(
                        "número de plataforma fuera de la lista: {number} (usa 1-{})",
                        PLATFORM_OPTIONS.len()
                    ))
                })?
        } else {
            Platform::parse(&OsString::from(token))?
        };
        if !selected.contains(&platform) {
            selected.push(platform);
        }
    }
    if selected.is_empty() {
        return Err(invalid(
            "selecciona al menos una plataforma (números o nombres separados por comas)",
        ));
    }
    Ok(selected)
}

/// Opciones de creación de un proyecto (flags o asistente interactivo).
struct NewOptions {
    id: Option<String>,
    platforms: Vec<Platform>,
    description: String,
    app_version: String,
}

/// `kairux new` sin argumentos: asistente interactivo limpio. Pide el
/// nombre del proyecto, el identificador, la descripción, la versión y
/// las plataformas; Enter acepta el valor predeterminado en cada paso y
/// las entradas inválidas se vuelven a pedir. Sin una terminal
/// (scripts/CI) falla con el uso en vez de quedarse esperando entrada.
fn interactive_new() -> io::Result<ExitCode> {
    if !io::stdin().is_terminal() {
        return Err(invalid(
            "kairux new sin argumentos es interactivo y requiere una terminal; \
             uso directo: kairux new <ruta> [--id <identificador>] [--platforms <lista>]",
        ));
    }

    println!("Crear un proyecto Kairux (Ctrl+C para cancelar).\n");

    let name = loop {
        let input = prompt_line("Nombre del proyecto [mi-app]: ")?;
        let candidate = if input.is_empty() {
            "mi-app"
        } else {
            input.as_str()
        };
        if project_name_is_valid(candidate) {
            break candidate.to_string();
        }
        eprintln!(
            "kairux: nombre inválido '{candidate}': empieza con una letra minúscula y usa solo letras ASCII minúsculas, números, guiones o guiones bajos"
        );
    };

    let default_id = format!("org.kairux.{}", name.replace('-', "_"));
    let id = loop {
        let input = prompt_line(&format!("Identificador [{default_id}]: "))?;
        let candidate = if input.is_empty() {
            default_id.clone()
        } else {
            input
        };
        if package_id_is_valid(&candidate) {
            break candidate;
        }
        eprintln!(
            "kairux: identificador inválido '{candidate}': usa dos o más segmentos como com.ejemplo.mi_app"
        );
    };

    let description = prompt_line("Descripción del proyecto (Enter para dejarla vacía): ")?;

    let app_version = loop {
        let input = prompt_line("Versión de la app [0.0.0]: ")?;
        let candidate = if input.is_empty() {
            "0.0.0"
        } else {
            input.as_str()
        };
        if app_version_is_valid(candidate) {
            break candidate.to_string();
        }
        eprintln!("kairux: versión inválida '{candidate}': usa el formato X.Y.Z, p. ej. 0.0.0");
    };

    let defaults = default_platforms();
    println!("\nPlataformas disponibles:");
    for (index, platform) in PLATFORM_OPTIONS.iter().enumerate() {
        let mark = if defaults.contains(platform) {
            " (predeterminada)"
        } else {
            ""
        };
        println!("  {}. {}{mark}", index + 1, platform.as_str());
    }
    let platforms = loop {
        let input = prompt_line(&format!(
            "\nSelecciona las plataformas (números o nombres, separados por comas) [{}]: ",
            format_platform_list(&defaults)
        ))?;
        match parse_platform_selection(&input, &defaults) {
            Ok(platforms) => break platforms,
            Err(error) => eprintln!("kairux: {error}"),
        }
    };

    new_project(
        Path::new(&name),
        NewOptions {
            id: Some(id),
            platforms,
            description,
            app_version,
        },
    )?;
    Ok(ExitCode::SUCCESS)
}

/// Parsea las opciones de `kairux new`: `--id <identificador>`,
/// `--platforms <android,linux,...>` (repetible), `--description <texto>`
/// y `--app-version <X.Y.Z>`, en cualquier orden. Sin `--platforms`, el
/// defecto es Android más la plataforma de escritorio de este host; la
/// versión por defecto es `0.0.0` y la descripción, vacía.
fn parse_new_args(args: &[OsString]) -> io::Result<NewOptions> {
    let mut id = None;
    let mut platforms: Vec<Platform> = Vec::new();
    let mut description = String::new();
    let mut app_version = "0.0.0".to_string();
    let mut index = 0;
    while index < args.len() {
        let flag = &args[index];
        if flag == "--id" {
            let value = args
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid("--id requiere el identificador del proyecto"))?;
            id = Some(
                value
                    .to_str()
                    .ok_or_else(|| invalid("identificador inválido"))?
                    .to_string(),
            );
            index += 2;
        } else if flag == "--platforms" {
            let value = args
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid("--platforms requiere una lista como android,linux"))?;
            let value = value
                .to_str()
                .ok_or_else(|| invalid("lista de plataformas inválida"))?;
            for platform in parse_platform_list(value)? {
                if !platforms.contains(&platform) {
                    platforms.push(platform);
                }
            }
            index += 2;
        } else if flag == "--description" {
            let value = args
                .get(index + 1)
                .ok_or_else(|| invalid("--description requiere el texto de descripción"))?;
            description = value
                .to_str()
                .ok_or_else(|| invalid("descripción inválida"))?
                .to_string();
            index += 2;
        } else if flag == "--app-version" {
            let value = args
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid("--app-version requiere una versión como 0.0.0"))?;
            app_version = value
                .to_str()
                .ok_or_else(|| invalid("versión de la app inválida"))?
                .to_string();
            index += 2;
        } else {
            return Err(invalid(format!(
                "opción no reconocida para new: {}\n\n{HELP}",
                flag.to_string_lossy()
            )));
        }
    }
    if platforms.is_empty() {
        platforms = default_platforms();
    }
    Ok(NewOptions {
        id,
        platforms,
        description,
        app_version,
    })
}

/// Versión de app `X.Y.Z` con componentes numéricos (p. ej. `0.0.0`).
fn app_version_is_valid(version: &str) -> bool {
    let mut parts = version.split('.');
    (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    }) && parts.next().is_none()
}

/// Escapa un texto como string básico TOML (`"..."`).
fn toml_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for ch in value.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            c if c.is_control() => escaped.push_str(&format!("\\u{:04X}", c as u32)),
            c => escaped.push(c),
        }
    }
    escaped.push('"');
    escaped
}

/// Convierte `android,linux,mac` en plataformas (alias admitidos,
/// duplicados eliminados, orden conservado).
fn parse_platform_list(value: &str) -> io::Result<Vec<Platform>> {
    let mut platforms = Vec::new();
    for part in value.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(invalid(
                "lista de plataformas inválida: usa algo como android,linux (sin comas vacías)",
            ));
        }
        let platform = Platform::parse(&OsString::from(part))?;
        if !platforms.contains(&platform) {
            platforms.push(platform);
        }
    }
    if platforms.is_empty() {
        return Err(invalid(
            "lista de plataformas inválida: usa algo como android,linux",
        ));
    }
    Ok(platforms)
}

/// Plataformas por defecto al crear un proyecto: Android más la
/// plataforma de escritorio de este host, si la hay.
fn default_platforms() -> Vec<Platform> {
    let mut platforms = vec![Platform::Android];
    if let Some(host) = Platform::host() {
        platforms.push(host);
    }
    platforms
}

fn format_platform_list(platforms: &[Platform]) -> String {
    platforms
        .iter()
        .map(|platform| platform.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn new_project(path: &Path, options: NewOptions) -> io::Result<()> {
    let name = path.file_name().and_then(|part| part.to_str())
        .filter(|name| project_name_is_valid(name))
        .ok_or_else(|| invalid("usa un nombre como mi-app: empieza con una letra minúscula y usa solo letras ASCII minúsculas, números, guiones o guiones bajos"))?;
    let default_id = format!("org.kairux.{}", name.replace('-', "_"));
    let id = options.id.as_deref().unwrap_or(&default_id);
    if !package_id_is_valid(id) {
        return Err(invalid(
            "el identificador debe tener dos o más segmentos como com.ejemplo.mi_app. Cada segmento empieza con letra ASCII y admite letras, números y guion bajo",
        ));
    }
    if !app_version_is_valid(&options.app_version) {
        return Err(invalid(format!(
            "versión de la app inválida '{}': usa el formato X.Y.Z, p. ej. 0.0.0",
            options.app_version
        )));
    }
    let platforms = &options.platforms;
    let android_enabled = platforms.contains(&Platform::Android);
    let desktop_enabled = platforms.iter().any(|platform| {
        matches!(
            platform,
            Platform::Linux | Platform::Windows | Platform::Macos
        )
    });

    let title = display_name(name);
    let local_dependency = env::var_os("KAIRUX_ROOT").map(PathBuf::from);
    let dependency = match local_dependency {
        Some(_) => {
            let sdk = sdk_root()?;
            format!(
                "kairux = {{ version = \"{SDK_VERSION}\", path = {} }}",
                toml_string(&toml_path(&sdk)?)
            )
        }
        None => format!(
            "kairux = {{ version = \"{SDK_VERSION}\", git = \"{SDK_REPO_URL}\", rev = \"{SDK_REV}\" }}"
        ),
    };
    let cargo = include_str!("../templates/Cargo.toml.in")
        .replace("__NAME__", name)
        .replace("__VERSION__", &options.app_version)
        .replace("__KAIRUX_DEPENDENCY__", &dependency);
    // El codigo de la app manda en renderizado/ventana: con escritorio
    // habilitado, su configuracion va en desktop/window.rc (fichero de
    // plataforma); sin escritorio, valores iniciales en el propio codigo.
    let window_config = if desktop_enabled {
        "include_str!(\"../../desktop/window.rc\")"
    } else {
        "\"width = 640\\nheight = 420\\nscale = 1\\n\""
    };
    let app = include_str!("../templates/app.rs")
        .replace("__TITLE__", &title)
        .replace("__WINDOW_CONFIG__", window_config);
    let manifest = include_str!("../templates/AndroidManifest.xml")
        .replace("__ID__", id)
        .replace("__TITLE__", &title)
        .replace("__VERSION__", &options.app_version);
    // Configuración base del proyecto: datos de la app (nombre, título,
    // paquete, versión y descripción), plataformas habilitadas, paquetes
    // usados y gestión de assets. `build`/`run` respetan `platforms`; el
    // resto es la ficha editable del proyecto desde el principio.
    // Empaquetado Android (por plataforma, en la base): version_code.
    let android_section = if android_enabled {
        "\n[android]\nversion_code = 1\n"
    } else {
        ""
    };
    let platforms_toml = platforms
        .iter()
        .map(|platform| format!("\"{}\"", platform.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let project_config = format!(
        "# Configuración base del proyecto (generada por `kairux new`).\n\
          # Datos de la app, plataformas habilitadas, paquetes usados y assets.\n\
         # Edita este fichero para adaptarlos; `kairux build/run <plataforma>`\n\
         # solo acepta las plataformas listadas en `platforms`.\n\
         schema = 2\n\
         platforms = [{platforms_toml}]\n\
         \n\
         [app]\n\
         name = {name_toml}\n\
         title = {title_toml}\n\
         package = {package_toml}\n\
         version = {version_toml}\n\
         description = {description_toml}\n\
         {android_section}\
         [packages]\n\
          # Paquetes usados por el proyecto (la misma dependencia que declara\n\
          # Cargo.toml). Por defecto queda fijada a una revisión Git exacta;\n\
          # KAIRUX_ROOT solo habilita el modo local explícito.\n\
          {dependency}\n\
         \n\
         [assets]\n\
         # Recursos propios de la app: fuentes, imágenes, iconos y logo.\n\
         # Los directorios se crean con el proyecto; coloca ahí tus ficheros\n\
         # (p. ej. una fuente en `fonts/`, el logo en `icons/logo.svg`).\n\
         root = \"assets\"\n\
         fonts = \"assets/fonts\"\n\
         images = \"assets/images\"\n\
         icons = \"assets/icons\"\n\
         logo = \"assets/icons/logo.svg\"\n",
        name_toml = toml_string(name),
        title_toml = toml_string(&title),
        package_toml = toml_string(id),
        version_toml = toml_string(&options.app_version),
        description_toml = toml_string(&options.description),
        dependency = dependency,
    );

    // Solo se generan los recursos de las plataformas habilitadas: el
    // dibujo/logica y el titulo inicial van en el codigo (lib/src/app.rs);
    // la ventana de escritorio tiene su fichero de plataforma
    // (desktop/window.rc, solo si hay escritorio habilitado).
    let mut files: Vec<(&str, String)> = vec![
        (".gitignore", "target/\n".to_string()),
        ("kairux.toml", project_config),
        ("Cargo.toml", cargo),
        (
            "lib/main.rs",
            include_str!("../templates/main.rs").to_string(),
        ),
        ("lib/src/app.rs", app),
        // Esqueleto de assets declarado en kairux.toml (fuentes, imágenes, iconos/logo).
        ("assets/fonts/.gitkeep", String::new()),
        ("assets/images/.gitkeep", String::new()),
        ("assets/icons/.gitkeep", String::new()),
    ];
    if desktop_enabled {
        // Configuracion de escritorio (plataforma), incluida por app.rs.
        files.push((
            "desktop/window.rc",
            "width = 640\nheight = 420\nscale = 1\n".to_string(),
        ));
    }
    if android_enabled {
        files.push(("android/AndroidManifest.xml", manifest));
        files.push((
            "android/res/drawable/ic_launcher.xml",
            include_str!("../templates/ic_launcher.xml").to_string(),
        ));
    }

    fs::create_dir(path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("no se pudo crear {}: {error}", path.display()),
        )
    })?;
    for (relative, content) in &files {
        let file = path.join(relative);
        fs::create_dir_all(file.parent().expect("archivo dentro del proyecto"))?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(file)?
            .write_all(content.as_bytes())?;
    }
    println!("Proyecto creado en {}", path.display());
    println!("  nombre: {name}");
    println!("  identificador: {id}");
    println!("  versión: {}", options.app_version);
    if !options.description.is_empty() {
        println!("  descripción: {}", options.description);
    }
    println!("  plataformas: {}", format_platform_list(platforms));
    println!("  configuración: kairux.toml");
    Ok(())
}

fn project_name_is_valid(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
}

fn package_id_is_valid(id: &str) -> bool {
    id.contains('.')
        && id.split('.').all(|part| {
            let mut bytes = part.bytes();
            bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
                && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}

fn display_name(name: &str) -> String {
    name.split(['-', '_'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let (initial, rest) = word.split_at(1);
            format!("{}{rest}", initial.to_ascii_uppercase())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn toml_path(path: &Path) -> io::Result<String> {
    let path = path
        .to_str()
        .ok_or_else(|| invalid("la ruta a Kairux debe ser UTF-8"))?;
    let mut escaped = String::new();
    for ch in path.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            ch if ch.is_control() => escaped.push_str(&format!("\\u{:04X}", ch as u32)),
            ch => escaped.push(ch),
        }
    }
    Ok(escaped)
}

/// Plataformas destino de `build`/`run`. Android usa el host/pipeline
/// propio; linux/windows/macos usan el host de escritorio compilado
/// nativamente en el host actual; ios todavía no tiene host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    Android,
    Linux,
    Ios,
    Windows,
    Macos,
}

impl Platform {
    fn parse(value: &OsString) -> io::Result<Self> {
        match value.to_str() {
            Some("android") => Ok(Self::Android),
            Some("linux") => Ok(Self::Linux),
            Some("ios") => Ok(Self::Ios),
            Some("windows") => Ok(Self::Windows),
            Some("macos" | "mac") => Ok(Self::Macos),
            _ => Err(invalid(format!(
                "plataforma desconocida: '{}'. Plataformas disponibles: android, linux, ios, windows, macos (alias mac)",
                value.to_string_lossy()
            ))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Linux => "linux",
            Self::Ios => "ios",
            Self::Windows => "windows",
            Self::Macos => "macos",
        }
    }

    /// Plataforma del host donde se ejecuta este CLI, si tiene host de
    /// escritorio o pipeline propio.
    fn host() -> Option<Self> {
        if cfg!(target_os = "linux") {
            Some(Self::Linux)
        } else if cfg!(target_os = "macos") {
            Some(Self::Macos)
        } else if cfg!(target_os = "windows") {
            Some(Self::Windows)
        } else {
            None
        }
    }

    fn host_name() -> String {
        Self::host()
            .map(|platform| platform.as_str().to_string())
            .unwrap_or_else(|| std::env::consts::OS.to_string())
    }
}

fn build_platform(platform: Platform) -> io::Result<ExitCode> {
    let project = env::current_dir()?;
    require_platform_enabled(&project, platform)?;
    validate_project(&project, platform)?;
    match platform {
        Platform::Android => {
            sync_from_config(&project, Platform::Android)?;
            let sdk = sdk_root()?;
            invoke_build(&sdk, &project, "project", None)
        }
        Platform::Ios => Err(invalid(
            "la plataforma ios aún no está implementada: todavía no existe un host iOS (platforms/ios)",
        )),
        desktop => desktop_build(&project, desktop),
    }
}

fn run_platform(
    platform: Platform,
    serial: Option<OsString>,
    once: bool,
    backend: Option<String>,
) -> io::Result<ExitCode> {
    let project = env::current_dir()?;
    require_platform_enabled(&project, platform)?;
    validate_project(&project, platform)?;
    match platform {
        Platform::Android => {
            let serial = serial
                .or_else(|| env::var_os("ANDROID_SERIAL"))
                .unwrap_or_default();
            sync_from_config(&project, Platform::Android)?;
            let sdk = sdk_root()?;
            android_run(&sdk, &project, &serial, once, backend.as_deref())
        }
        Platform::Ios => Err(invalid(
            "la plataforma ios aún no está implementada: todavía no existe un host iOS (platforms/ios)",
        )),
        desktop => {
            if serial.is_some() {
                return Err(invalid(
                    "--serial solo aplica a run android (para elegir el teléfono físico)",
                ));
            }
            if backend.is_some() {
                return Err(invalid(
                    "--backend solo aplica a run android (backend Vulkan experimental en el teléfono)",
                ));
            }
            desktop_run(&project, desktop, once)
        }
    }
}

/// Parsea las opciones de `run <plataforma>`: `--serial <serial>` (solo
/// Android), `--once` y `--backend auto|cpu|gpu` (solo Android), en
/// cualquier orden. Devuelve el serial solo si se pasó explícitamente
/// con `--serial`.
fn parse_run_args(args: &[OsString]) -> io::Result<(Option<OsString>, bool, Option<String>)> {
    let mut serial = None;
    let mut once = false;
    let mut backend = None;
    let mut index = 0;
    while index < args.len() {
        let flag = &args[index];
        if flag == "--serial" {
            let value = args
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid("--serial requiere el identificador ADB del teléfono"))?;
            serial = Some(value.clone());
            index += 2;
        } else if flag == "--once" {
            once = true;
            index += 1;
        } else if flag == "--backend" {
            let value = args
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid("--backend requiere auto, cpu o gpu"))?;
            let value = value.to_string_lossy().into_owned();
            if !matches!(value.as_str(), "auto" | "cpu" | "gpu") {
                return Err(invalid(format!(
                    "--backend admite auto, cpu o gpu (recibido: {value})"
                )));
            }
            backend = Some(value);
            index += 2;
        } else {
            return Err(invalid(format!(
                "opción no reconocida para run: {}\n\n{HELP}",
                flag.to_string_lossy()
            )));
        }
    }
    Ok((serial, once, backend))
}

/// Configuración base del proyecto (`kairux.toml`): datos del proyecto
/// (identidad, plataformas, paquetes, assets) y empaquetado por
/// plataforma (`[android] version_code`). No contiene renderizado, dibujo
/// ni lógica de pantallas: eso vive en el código de la app
/// (`lib/src/app.rs`), y la ventana de escritorio en su fichero de
/// plataforma (`desktop/window.rc`). Los ficheros derivados de
/// empaquetado (Cargo.toml, manifiesto Android) se sincronizan desde
/// aquí en cada build/run.
#[derive(Debug, Default)]
struct ProjectConfig {
    platforms: Vec<Platform>,
    name: Option<String>,
    title: Option<String>,
    package: Option<String>,
    version: Option<String>,
    #[allow(dead_code)]
    description: Option<String>,
    kairux_path: Option<String>,
    android_version_code: Option<String>,
}

/// Lee `kairux.toml` si existe (proyectos antiguos sin él: `None`, sin
/// restricción ni sincronización). Parser mínimo, sin dependencias.
fn read_project_config(project: &Path) -> io::Result<Option<ProjectConfig>> {
    let path = project.join("kairux.toml");
    if !path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| invalid(format!("no se pudo leer {}: {error}", path.display())))?;
    let mut config = ProjectConfig::default();
    let mut section = String::new();
    let mut platforms_found = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            section = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match (section.as_str(), key) {
            (_, "platforms") => {
                let (Some(start), Some(end)) = (value.find('['), value.rfind(']')) else {
                    return Err(invalid(
                        "kairux.toml: platforms debe ser una lista como [\"android\", \"linux\"]",
                    ));
                };
                platforms_found = true;
                config.platforms.clear();
                for (index, token) in value[start + 1..end].split('"').enumerate() {
                    if index % 2 == 1 && !token.is_empty() {
                        let parsed = Platform::parse(&OsString::from(token)).map_err(|_| {
                            invalid(format!(
                                "kairux.toml: plataforma inválida '{token}' en platforms (válidas: android, linux, ios, windows, macos)"
                            ))
                        })?;
                        if !config.platforms.contains(&parsed) {
                            config.platforms.push(parsed);
                        }
                    }
                }
            }
            ("app", "name") => config.name = Some(toml_unquote(value)),
            ("app", "title") => config.title = Some(toml_unquote(value)),
            ("app", "package") => config.package = Some(toml_unquote(value)),
            ("app", "version") => config.version = Some(toml_unquote(value)),
            ("app", "description") => config.description = Some(toml_unquote(value)),
            ("packages", "kairux") => config.kairux_path = quoted_after_key(value, "path"),
            ("android", "version_code") => config.android_version_code = Some(raw_value(value)),
            _ => {}
        }
    }
    if !platforms_found {
        return Err(invalid(
            "kairux.toml no declara la clave platforms; añádela (p. ej. platforms = [\"android\", \"linux\"])",
        ));
    }
    Ok(Some(config))
}

fn toml_unquote(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(quoted) = raw.strip_prefix('"') {
        let mut value = String::new();
        let mut chars = quoted.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => value.push('\n'),
                    Some('t') => value.push('\t'),
                    Some(other) => value.push(other),
                    None => break,
                },
                other => value.push(other),
            }
        }
        value
    } else {
        raw_value(raw)
    }
}

fn raw_value(raw: &str) -> String {
    raw.split('#').next().unwrap_or(raw).trim().to_string()
}

fn quoted_after_key(value: &str, key: &str) -> Option<String> {
    let start = value.find(key)?;
    let rest = value[start..].split_once('=')?.1.trim();
    let rest = rest.strip_prefix('"')?;
    let slug = rest.split('"').next()?;
    Some(slug.to_string())
}

fn require_platform_enabled(project: &Path, platform: Platform) -> io::Result<()> {
    let Some(config) = read_project_config(project)? else {
        return Ok(());
    };
    if config.platforms.contains(&platform) {
        return Ok(());
    }
    let list = if config.platforms.is_empty() {
        "ninguna".to_string()
    } else {
        format_platform_list(&config.platforms)
    };
    Err(invalid(format!(
        "la plataforma {} no está habilitada en este proyecto (habilitadas en kairux.toml: {list}). Edita platforms = [...] en kairux.toml para habilitarla (y añade sus recursos si no existen en el proyecto)",
        platform.as_str()
    )))
}

/// Deriva los ficheros de configuración desde `kairux.toml` antes de
/// compilar: `Cargo.toml` (nombre, versión, binario y ruta de `kairux`)
/// y, en Android, el manifiesto (paquete, `versionName`, etiqueta). El
/// usuario solo edita `kairux.toml`; estos ficheros son derivados.
fn sync_from_config(project: &Path, platform: Platform) -> io::Result<()> {
    let Some(config) = read_project_config(project)? else {
        return Ok(());
    };
    if let Some(name) = &config.name
        && !project_name_is_valid(name)
    {
        return Err(invalid(format!(
            "kairux.toml: nombre de app inválido '{name}' en [app] name (minúsculas, números, guiones o guiones bajos)"
        )));
    }
    if let Some(version) = &config.version
        && !app_version_is_valid(version)
    {
        return Err(invalid(format!(
            "kairux.toml: versión inválida '{version}' en [app] version (usa X.Y.Z, p. ej. 0.0.0)"
        )));
    }
    if let Some(package) = &config.package
        && !package_id_is_valid(package)
    {
        return Err(invalid(format!(
            "kairux.toml: paquete inválido '{package}' en [app] package (como com.ejemplo.mi_app)"
        )));
    }
    if let Some(code) = &config.android_version_code
        && !matches!(code.parse::<u32>(), Ok(code) if code > 0)
    {
        return Err(invalid(format!(
            "kairux.toml: version_code inválido '{code}' en [android] version_code (entero positivo, p. ej. 1)"
        )));
    }
    sync_cargo_toml(project, &config)?;
    if platform == Platform::Android {
        sync_android_manifest(project, &config)?;
    }
    Ok(())
}

fn sync_cargo_toml(project: &Path, config: &ProjectConfig) -> io::Result<()> {
    let path = project.join("Cargo.toml");
    if !path.is_file() {
        return Ok(());
    }
    let original = fs::read_to_string(&path)
        .map_err(|error| invalid(format!("no se pudo leer {}: {error}", path.display())))?;
    let mut section = String::new();
    let mut output: Vec<String> = Vec::new();
    for line in original.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            output.push(line.to_string());
            continue;
        }
        let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
        let key = trimmed
            .split_once('=')
            .map(|(key, _)| key.trim())
            .unwrap_or("");
        let replacement = match (section.as_str(), key) {
            ("package", "name") => config
                .name
                .as_ref()
                .map(|name| format!("{indent}name = {}", toml_string(name))),
            ("package", "version") => config
                .version
                .as_ref()
                .map(|version| format!("{indent}version = {}", toml_string(version))),
            ("bin", "name") => config
                .name
                .as_ref()
                .map(|name| format!("{indent}name = {}", toml_string(name))),
            ("dependencies", "kairux") => config
                .kairux_path
                .as_ref()
                .map(|path| replace_toml_path_value(line, path)),
            _ => None,
        };
        output.push(replacement.unwrap_or_else(|| line.to_string()));
    }
    let mut updated = output.join("\n");
    if original.ends_with('\n') {
        updated.push('\n');
    }
    if updated != original {
        fs::write(&path, updated)
            .map_err(|error| invalid(format!("no se pudo escribir {}: {error}", path.display())))?;
    }
    Ok(())
}

fn replace_toml_path_value(line: &str, new_path: &str) -> String {
    if let Some(path_pos) = line.find("path")
        && let Some(eq) = line[path_pos..].find('=')
        && let Some(open) = line[path_pos + eq + 1..].find('"')
    {
        let start = path_pos + eq + 1 + open;
        if let Some(close) = line[start + 1..].find('"') {
            let end = start + 1 + close;
            return format!(
                "{}{}{}",
                &line[..start],
                toml_string(new_path),
                &line[end + 1..]
            );
        }
    }
    let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
    format!("{indent}kairux = {{ path = {} }}", toml_string(new_path))
}

fn sync_android_manifest(project: &Path, config: &ProjectConfig) -> io::Result<()> {
    let path = project.join("android/AndroidManifest.xml");
    if !path.is_file() {
        return Ok(());
    }
    let original = fs::read_to_string(&path)
        .map_err(|error| invalid(format!("no se pudo leer {}: {error}", path.display())))?;
    let mut updated = original.clone();
    if let Some(package) = &config.package {
        updated = replace_xml_attr(&updated, "package", package);
    }
    if let Some(version) = &config.version {
        updated = replace_xml_attr(&updated, "android:versionName", version);
    }
    if let Some(code) = &config.android_version_code {
        updated = replace_xml_attr(&updated, "android:versionCode", code);
    }
    if let Some(label) = config.title.as_ref().or(config.name.as_ref()) {
        updated = replace_xml_attr(&updated, "android:label", label);
    }
    if updated != original {
        fs::write(&path, updated)
            .map_err(|error| invalid(format!("no se pudo escribir {}: {error}", path.display())))?;
    }
    Ok(())
}

fn replace_xml_attr(text: &str, attr: &str, value: &str) -> String {
    let needle = format!("{attr}=\"");
    let Some(start) = text.find(&needle) else {
        return text.to_string();
    };
    let value_start = start + needle.len();
    let Some(end) = text[value_start..].find('"') else {
        return text.to_string();
    };
    let value_end = value_start + end;
    format!(
        "{}{}{}",
        &text[..value_start],
        xml_escape_attr(value),
        &text[value_end..]
    )
}

fn xml_escape_attr(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn validate_project(project: &Path, platform: Platform) -> io::Result<()> {
    let mut required = vec!["Cargo.toml", "lib/src/app.rs"];
    if platform == Platform::Android {
        required.push("android/AndroidManifest.xml");
    }
    for required in required {
        if !project.join(required).is_file() {
            return Err(invalid(format!(
                "falta {required}. Ejecuta el comando desde la raíz de la app"
            )));
        }
    }
    Ok(())
}

/// Invoca `platforms/android/build.sh` en modo `project` (release, sin
/// instalar) o `run` (debug + instalar/abrir) y propaga su código de salida.
fn invoke_build(
    sdk: &Path,
    project: &Path,
    mode: &str,
    serial: Option<&OsString>,
) -> io::Result<ExitCode> {
    let mut builder = Command::new("bash");
    builder
        .arg(sdk.join("platforms/android/build.sh"))
        .arg(mode)
        .current_dir(project);
    if let Some(serial) = serial {
        builder.arg(serial);
    }
    let status = builder.status()?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from))
}

fn set_backend_property(serial: &OsString, backend: &str) -> io::Result<()> {
    let status = Command::new("adb")
        .arg("-s")
        .arg(serial)
        .args(["shell", "setprop", "debug.kairux.backend", backend])
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "no se pudo fijar debug.kairux.backend={backend} en el teléfono"
        )));
    }
    Ok(())
}

fn android_run(
    sdk: &Path,
    project: &Path,
    serial: &OsString,
    once: bool,
    backend: Option<&str>,
) -> io::Result<ExitCode> {
    if once {
        if let Some(backend) = backend {
            // Resolve the physical device first so the
            // property lands on the same phone the APK opens.
            let device = Command::new("bash")
                .arg(sdk.join("platforms/android/install.sh"))
                .arg("--select")
                .arg(serial)
                .output()?;
            if !device.status.success() {
                return Err(io::Error::other(
                    String::from_utf8_lossy(&device.stderr).trim(),
                ));
            }
            let resolved = OsString::from(String::from_utf8_lossy(&device.stdout).trim());
            set_backend_property(&resolved, backend)?;
        }
        return invoke_build(sdk, project, "run", Some(serial));
    }

    let device = Command::new("bash")
        .arg(sdk.join("platforms/android/install.sh"))
        .arg("--select")
        .arg(serial)
        .output()?;
    if !device.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&device.stderr).trim(),
        ));
    }
    let serial = OsString::from(String::from_utf8_lossy(&device.stdout).trim());
    if let Some(backend) = backend {
        set_backend_property(&serial, backend)?;
    }
    let package = read_project_config(project)?
        .and_then(|config| config.package)
        .or_else(|| {
            let manifest = fs::read_to_string(project.join("android/AndroidManifest.xml")).ok()?;
            Some(
                manifest
                    .split_once("package=\"")?
                    .1
                    .split_once('"')?
                    .0
                    .to_owned(),
            )
        })
        .filter(|package| package_id_is_valid(package))
        .ok_or_else(|| invalid("no se pudo identificar el paquete Android"))?;
    let app = project.join("lib/src/app.rs");
    let mut applied = fs::read_to_string(&app)?;
    let mut baseline = snapshot_sources(project, sdk);
    let status = invoke_build(sdk, project, "run", Some(&serial))?;
    if status != ExitCode::SUCCESS {
        return Ok(status);
    }
    println!(
        "kairux run: guarda app.rs para actualizar las regiones de widgets. Ctrl+C para salir."
    );
    loop {
        let previous = baseline.clone();
        wait_for_source_change_at(project, sdk, &mut baseline, Duration::from_millis(150));
        let layouts = project.join("lib/src");
        for (path, stamp) in &baseline {
            if previous.get(path) == Some(stamp)
                || path.parent() != Some(&layouts)
                || path.extension().and_then(|ext| ext.to_str()) != Some("kui")
            {
                continue;
            }
            let Some(region) = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| {
                    !stem.is_empty()
                        && stem
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                })
            else {
                eprintln!(
                    "kairux run: nombre de región inválido en {}",
                    path.display()
                );
                continue;
            };
            let result = fs::read_to_string(path).and_then(|source| {
                send_live_patch(&serial, &package, &format!("layout\t{region}\n{source}"))
            });
            match result {
                Ok(()) => println!("kairux run: región {region} actualizada en el proceso activo."),
                Err(error) => eprintln!("kairux run: {error}"),
            }
        }
        if previous.iter().any(|(path, stamp)| {
            path != &app
                && baseline.get(path) != Some(stamp)
                && !(baseline.contains_key(path)
                    && path.parent() == Some(&layouts)
                    && path.extension().is_some_and(|ext| ext == "kui"))
        }) || baseline.keys().any(|path| {
            path != &app
                && !previous.contains_key(path)
                && !(path.parent() == Some(&layouts)
                    && path.extension().is_some_and(|ext| ext == "kui"))
        }) {
            eprintln!("kairux run: cambio fuera de app.rs. Reinicia el comando para compilarlo.");
            continue;
        }
        let current = fs::read_to_string(&app)?;
        if applied == current {
            continue;
        }
        use kairux::live_layout::{inline_changes, rust_widget_changes, scaffold_changes};
        let patches = rust_widget_changes(&applied, &current)
            .and_then(|changes| {
                if changes.is_some() {
                    Ok(changes)
                } else {
                    inline_changes(&applied, &current)
                }
            })
            .and_then(|changes| {
                if changes.is_some() {
                    Ok(changes)
                } else {
                    scaffold_changes(&applied, &current)
                }
            });
        match patches {
            Ok(Some(patches)) => {
                let result = patches.iter().try_for_each(|(region, source)| {
                    send_live_patch(&serial, &package, &format!("layout\t{region}\n{source}"))?;
                    println!("kairux run: región {region} actualizada en el proceso activo.");
                    Ok::<(), io::Error>(())
                });
                match result {
                    Ok(()) => applied = current,
                    Err(error) => eprintln!("kairux run: {error}"),
                }
                continue;
            }
            Ok(None) => {}
            Err(error) => {
                eprintln!("kairux run: {error}");
                continue;
            }
        }
        let Some((before, after)) = live_text_change(&applied, &current) else {
            eprintln!(
                "kairux run: edita una región recargable o un literal theme.text(\"…\"); otros cambios requieren compilar de nuevo."
            );
            continue;
        };
        match send_live_patch(&serial, &package, &format!("{before}\t{after}")) {
            Ok(()) => {
                applied = current;
                println!("kairux run: texto actualizado en el proceso activo.");
            }
            Err(error) => eprintln!("kairux run: {error}"),
        }
    }
}

fn live_text_change<'a>(before: &'a str, after: &'a str) -> Option<(&'a str, &'a str)> {
    if before.lines().count() != after.lines().count() {
        return None;
    }
    let mut changed = before
        .lines()
        .zip(after.lines())
        .filter(|(old, new)| old != new);
    let (old, new) = changed.next()?;
    if changed.next().is_some() {
        return None;
    }
    let (old_prefix, old_rest) = old.split_once("theme.text(\"")?;
    let (new_prefix, new_rest) = new.split_once("theme.text(\"")?;
    let (old_text, old_suffix) = old_rest.split_once("\")")?;
    let (new_text, new_suffix) = new_rest.split_once("\")")?;
    let plain = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|ch| !ch.is_control() && ch != '\\' && ch != '"')
    };
    (old_prefix == new_prefix
        && old_suffix == new_suffix
        && old_text != new_text
        && plain(old_text)
        && plain(new_text))
    .then_some((old_text, new_text))
}

fn send_live_patch(serial: &OsString, package: &str, patch: &str) -> io::Result<()> {
    let upload = format!(
        "run-as {package} sh -c 'rm -f files/kairux-live-text.ack && cat > files/kairux-live-text.upload && mv files/kairux-live-text.upload files/kairux-live-text'"
    );
    let mut adb = Command::new("adb")
        .args(["-s"])
        .arg(serial)
        .args(["shell", "-T", &upload])
        .stdin(Stdio::piped())
        .spawn()?;
    let written = adb
        .stdin
        .take()
        .expect("stdin de adb")
        .write_all(patch.as_bytes());
    let status = adb.wait()?;
    written?;
    if !status.success() {
        return Err(io::Error::other(
            "no se pudo enviar la actualización al teléfono",
        ));
    }
    for _ in 0..15 {
        std::thread::sleep(Duration::from_millis(120));
        let ack = Command::new("adb")
            .args(["-s"])
            .arg(serial)
            .args([
                "shell",
                "run-as",
                package,
                "cat",
                "files/kairux-live-text.ack",
            ])
            .output()?;
        if ack.status.success() {
            return if ack.stdout == b"ok" {
                Ok(())
            } else {
                Err(io::Error::other(
                    String::from_utf8_lossy(&ack.stdout).into_owned(),
                ))
            };
        }
    }
    Err(io::Error::other(
        "el teléfono no confirmó la actualización de la vista",
    ))
}

fn require_desktop_host(platform: Platform) -> io::Result<()> {
    if Platform::host() == Some(platform) {
        return Ok(());
    }
    Err(invalid(format!(
        "build/run {} requiere ejecutarse en un host {} (este host es {}); la compilación cruzada de escritorio aún no está soportada. Usa la plataforma de este host o android.",
        platform.as_str(),
        platform.as_str(),
        Platform::host_name()
    )))
}

fn cargo_build(project: &Path, release: bool) -> io::Result<ExitCode> {
    let mut command = Command::new("cargo");
    command.arg("build");
    if release {
        command.arg("--release");
    }
    command.current_dir(project);
    let status = command.status()?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from))
}

/// Nombre del binario de escritorio del proyecto: `[[bin]] name` si
/// existe, si no el `name` del paquete, si no el nombre de la carpeta.
fn desktop_binary_name(project: &Path) -> String {
    let manifest = fs::read_to_string(project.join("Cargo.toml")).unwrap_or_default();
    let (mut package, mut binary) = (None, None);
    let mut section = "";
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.trim_matches(|c| c == '[' || c == ']');
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "name" {
            continue;
        }
        let name = value.trim().trim_matches('"').to_string();
        if section == "package" && package.is_none() {
            package = Some(name);
        } else if section == "bin" && binary.is_none() {
            binary = Some(name);
        }
    }
    binary.or(package).unwrap_or_else(|| {
        project
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "app".to_string())
    })
}

fn desktop_binary_path(project: &Path, release: bool) -> PathBuf {
    let profile = if release { "release" } else { "debug" };
    let name = desktop_binary_name(project);
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name
    };
    project.join("target").join(profile).join(file)
}

fn desktop_build(project: &Path, platform: Platform) -> io::Result<ExitCode> {
    require_desktop_host(platform)?;
    sync_from_config(project, platform)?;
    let code = cargo_build(project, true)?;
    if code == ExitCode::SUCCESS {
        println!(
            "kairux build {}: binario en {}",
            platform.as_str(),
            desktop_binary_path(project, true).display()
        );
    }
    Ok(code)
}

fn spawn_desktop_app(binary: &Path) -> io::Result<std::process::Child> {
    Command::new(binary)
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .spawn()
}

fn desktop_run(project: &Path, platform: Platform, once: bool) -> io::Result<ExitCode> {
    require_desktop_host(platform)?;
    let sdk = sdk_root()?;

    if once {
        sync_from_config(project, platform)?;
        let binary = desktop_binary_path(project, false);
        let code = cargo_build(project, false)?;
        if code != ExitCode::SUCCESS {
            return Ok(code);
        }
        let status = spawn_desktop_app(&binary)?.wait()?;
        return Ok(status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from));
    }

    println!(
        "kairux run {}: desarrollo con hot reload (debug). Ctrl+C para salir.",
        platform.as_str()
    );
    println!(
        "kairux run: al guardar un cambio se recompila y reabre la app; cerrar la ventana sale."
    );
    let mut baseline = snapshot_sources(project, &sdk);
    loop {
        if let Err(error) = sync_from_config(project, platform) {
            eprintln!("kairux run: {error}");
            wait_for_source_change(project, &sdk, &mut baseline);
            continue;
        }
        match cargo_build(project, false) {
            Ok(ExitCode::SUCCESS) => {}
            Ok(_) => {
                eprintln!(
                    "kairux run: la compilación falló; corrige el error y guarda para reintentar."
                );
                wait_for_source_change(project, &sdk, &mut baseline);
                continue;
            }
            Err(error) => {
                eprintln!("kairux run: no se pudo ejecutar cargo: {error}");
                wait_for_source_change(project, &sdk, &mut baseline);
                continue;
            }
        }
        let binary = desktop_binary_path(project, false);
        let mut child = spawn_desktop_app(&binary)?;
        // Mientras la app está abierta: salir si se cierra la ventana;
        // recargar (matar + recompilar) si cambian las fuentes.
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if let Some(status) = child.try_wait()? {
                return Ok(status
                    .code()
                    .and_then(|code| u8::try_from(code).ok())
                    .map_or(ExitCode::FAILURE, ExitCode::from));
            }
            if snapshot_sources(project, &sdk) == baseline {
                continue;
            }
            std::thread::sleep(Duration::from_millis(400));
            let settled = snapshot_sources(project, &sdk);
            if settled != baseline {
                baseline = settled;
                println!("kairux run: cambio detectado, recargando (debug)...");
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
}

/// Espera (con debounce) hasta que las fuentes vigiladas cambien respecto
/// a `baseline`, y deja la foto asentada como nueva base.
fn wait_for_source_change(project: &Path, sdk: &Path, baseline: &mut SourceSnapshot) {
    wait_for_source_change_at(project, sdk, baseline, Duration::from_secs(1));
}

fn wait_for_source_change_at(
    project: &Path,
    sdk: &Path,
    baseline: &mut SourceSnapshot,
    interval: Duration,
) {
    loop {
        std::thread::sleep(interval);
        if snapshot_sources(project, sdk) == *baseline {
            continue;
        }
        std::thread::sleep(interval.min(Duration::from_millis(400)));
        let settled = snapshot_sources(project, sdk);
        if settled != *baseline {
            *baseline = settled;
            return;
        }
    }
}

/// Foto de las fuentes vigiladas: proyecto (`lib/`, `android/`,
/// `Cargo.toml`) y framework (`lib/`, plataformas, `Cargo.toml`),
/// ignorando cualquier directorio `target/` o `.git/`. Sin dependencias
/// externas: polling por (tamaño, mtime); los árboles de este repo son
/// pequeños y el coste por segundo es despreciable frente a una
/// compilación.
type SourceSnapshot = BTreeMap<PathBuf, (u64, SystemTime)>;

fn snapshot_sources(project: &Path, sdk: &Path) -> SourceSnapshot {
    let mut snapshot = SourceSnapshot::new();
    for root in [
        project.join("lib"),
        project.join("android"),
        project.join("Cargo.toml"),
        project.join("kairux.toml"),
        sdk.join("lib"),
        sdk.join("platforms"),
        sdk.join("Cargo.toml"),
    ] {
        collect_sources(&root, &mut snapshot);
    }
    snapshot
}

fn collect_sources(path: &Path, snapshot: &mut SourceSnapshot) {
    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    if metadata.is_dir() {
        let name = path.file_name().and_then(|part| part.to_str());
        if matches!(name, Some("target" | ".git")) {
            return;
        }
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            collect_sources(&entry.path(), snapshot);
        }
    } else if let Ok(modified) = metadata.modified() {
        snapshot.insert(path.to_path_buf(), (metadata.len(), modified));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn sdk_candidates_prefer_env_then_sibling_then_cache() {
        let manifest = Path::new("/tmp/checkouts/kairux-cli");
        let cache = Some(PathBuf::from("/cache/kairux"));
        // KAIRUX_ROOT definido: es el único candidato (si falla, se avisa).
        assert_eq!(
            sdk_candidates(manifest, Some(PathBuf::from("/opt/kairux")), cache.clone()),
            vec![PathBuf::from("/opt/kairux")],
        );
        // Sin variable: hermano compilado, su padre y la caché de descarga.
        assert_eq!(
            sdk_candidates(manifest, None, cache),
            vec![
                PathBuf::from("/tmp/checkouts/kairux"),
                PathBuf::from("/tmp/checkouts"),
                PathBuf::from("/cache/kairux"),
            ],
        );
    }

    #[test]
    fn parse_run_args_accepts_serial_and_once_in_any_order() {
        let args: Vec<OsString> = ["--once", "--serial", "phone-1"]
            .into_iter()
            .map(OsString::from)
            .collect();
        let (serial, once, _backend) = parse_run_args(&args).unwrap();
        assert_eq!(serial, Some(OsString::from("phone-1")));
        assert!(once);

        let args: Vec<OsString> = ["--serial", "phone-2"]
            .into_iter()
            .map(OsString::from)
            .collect();
        let (serial, once, _backend) = parse_run_args(&args).unwrap();
        assert_eq!(serial, Some(OsString::from("phone-2")));
        assert!(!once);

        let (serial, once, backend) = parse_run_args(&[]).unwrap();
        assert_eq!(serial, None);
        assert!(!once);
        assert_eq!(backend, None);
    }

    #[test]
    fn parse_run_args_accepts_backend_values() {
        for value in ["auto", "cpu", "gpu"] {
            let args: Vec<OsString> = ["--backend", value]
                .into_iter()
                .map(OsString::from)
                .collect();
            let (_, _, backend) = parse_run_args(&args).unwrap();
            assert_eq!(backend, Some(value.to_string()));
        }
        for args in [
            vec![OsString::from("--backend")],
            vec![OsString::from("--backend"), OsString::from("metal")],
            vec![OsString::from("--backend"), OsString::new()],
        ] {
            assert!(parse_run_args(&args).is_err());
        }
    }

    #[test]
    fn platform_parse_accepts_names_and_mac_alias() {
        let parse = |name: &str| Platform::parse(&OsString::from(name)).unwrap();
        assert_eq!(parse("android"), Platform::Android);
        assert_eq!(parse("linux"), Platform::Linux);
        assert_eq!(parse("ios"), Platform::Ios);
        assert_eq!(parse("windows"), Platform::Windows);
        assert_eq!(parse("macos"), Platform::Macos);
        assert_eq!(parse("mac"), Platform::Macos);

        let error = Platform::parse(&OsString::from("plan9")).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("android, linux, ios, windows, macos")
        );
    }

    #[test]
    fn platform_selection_accepts_numbers_names_and_defaults() {
        let defaults = vec![Platform::Android, Platform::Linux];
        assert_eq!(parse_platform_selection("", &defaults).unwrap(), defaults);
        assert_eq!(
            parse_platform_selection("1", &defaults).unwrap(),
            [Platform::Android]
        );
        assert_eq!(
            parse_platform_selection("3, android 1", &defaults).unwrap(),
            [Platform::Ios, Platform::Android]
        );
        assert_eq!(
            parse_platform_selection("mac", &defaults).unwrap(),
            [Platform::Macos]
        );
        assert!(parse_platform_selection("9", &defaults).is_err());
        assert!(parse_platform_selection("plan9", &defaults).is_err());
    }

    #[test]
    fn app_version_and_toml_string_are_validated_and_escaped() {
        assert!(app_version_is_valid("0.0.0"));
        assert!(app_version_is_valid("1.23.456"));
        assert!(!app_version_is_valid("1.0"));
        assert!(!app_version_is_valid("1.0.0.0"));
        assert!(!app_version_is_valid("v1.0.0"));
        assert!(!app_version_is_valid("1..0"));
        assert_eq!(toml_string("hola"), "\"hola\"");
        assert_eq!(toml_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn parse_run_args_rejects_unknown_options_and_empty_serial() {
        let args: Vec<OsString> = ["--nope"].into_iter().map(OsString::from).collect();
        assert!(parse_run_args(&args).is_err());
        let args: Vec<OsString> = ["--serial"].into_iter().map(OsString::from).collect();
        assert!(parse_run_args(&args).is_err());
    }
}
