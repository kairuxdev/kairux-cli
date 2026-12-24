use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static PROJECT_COUNTER: AtomicU64 = AtomicU64::new(0);

struct Projects(PathBuf);

impl Projects {
    fn new() -> Self {
        // Parallel tests in one process can observe the same clock
        // tick (notably on macOS), so uniqueness comes from the
        // timestamp plus a process-local counter, with retries if a
        // stale directory from an earlier run still occupies the path.
        for _ in 0..100 {
            let tick = PROJECT_COUNTER.fetch_add(1, Ordering::SeqCst) as u128;
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                ^ (tick.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let path =
                std::env::temp_dir().join(format!("kairux cli {} {nonce}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("could not create {}: {error}", path.display()),
            }
        }
        panic!("could not create a unique temporary project directory")
    }

    fn cli(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_kairux"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("KAIRUX_ROOT")
            .output()
            .unwrap()
    }
}

impl Drop for Projects {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_cli_in(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kairux"))
        .args(args)
        .current_dir(dir)
        .env_remove("KAIRUX_ROOT")
        .env_remove("ANDROID_SERIAL")
        .output()
        .unwrap()
}

#[test]
fn new_writes_app_identity_and_never_overwrites_an_existing_project() {
    let projects = Projects::new();
    let result = projects.cli(&["new", "mi-app", "--id", "com.ejemplo.pulso"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let app = projects.0.join("mi-app");
    for file in [
        "Cargo.toml",
        "kairux.toml",
        "lib/main.rs",
        "lib/src/app.rs",
        "app.rc",
        "android/res/drawable/ic_launcher.xml",
    ] {
        assert!(app.join(file).is_file(), "falta {file}");
    }
    // El dibujo/logica/titulo de las pantallas van en el codigo (app.rs),
    // no en kairux.toml: este solo guarda datos base del proyecto.
    let app_rs = fs::read_to_string(app.join("lib/src/app.rs")).unwrap();
    assert!(!app_rs.contains("kairux.toml"), "{app_rs}");
    assert!(!app_rs.contains("toml_value"), "{app_rs}");
    // KCP.01H: the generated scaffold carries no platform
    // window file and no mandatory size/scale keys.
    assert!(!app_rs.contains("desktop/window.rc"), "{app_rs}");
    assert!(!app_rs.contains("width = 640"), "{app_rs}");
    // Declarative routing scaffold: pages, per-page binding and the
    // startup route.
    assert!(app_rs.contains("RouterHost::new(Self::pages()"), "{app_rs}");
    assert!(app_rs.contains("GetPage::new(\"/settings\""), "{app_rs}");
    assert!(app_rs.contains("SettingsBinding"), "{app_rs}");
    assert!(app_rs.contains("bind_button"), "{app_rs}");
    let app_rc = fs::read_to_string(app.join("app.rc")).unwrap();
    assert!(app_rc.contains("title: \"Mi App\""), "{app_rc}");
    // La configuración base imprime nombre, identificador y plataformas, y
    // queda registrada en kairux.toml desde el principio.
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(stdout.contains("name: mi-app"), "{stdout}");
    assert!(stdout.contains("package ID: com.ejemplo.pulso"), "{stdout}");
    assert!(stdout.contains("platforms: android"), "{stdout}");
    let config = fs::read_to_string(app.join("kairux.toml")).unwrap();
    assert!(config.contains("schema = 2"), "{config}");
    assert!(config.contains("name = \"mi-app\""), "{config}");
    assert!(config.contains("title = \"Mi App\""), "{config}");
    assert!(
        config.contains("package = \"com.ejemplo.pulso\""),
        "{config}"
    );
    assert!(config.contains("version = \"0.0.0\""), "{config}");
    assert!(config.contains("description = \"\""), "{config}");
    assert!(config.contains("[packages]"), "{config}");
    assert!(config.contains("[android]"), "{config}");
    assert!(config.contains("version_code = 1"), "{config}");
    assert!(!config.contains("[desktop]"), "{config}");
    assert!(config.contains("[assets]"), "{config}");
    assert!(config.contains("fonts = \"assets/fonts\""), "{config}");
    assert!(config.contains("\"android\""), "{config}");
    // La versión base se propaga a Cargo y al manifiesto Android.
    let cargo = fs::read_to_string(app.join("Cargo.toml")).unwrap();
    assert!(cargo.contains("version = \"0.0.0\""), "{cargo}");
    assert!(
        cargo.contains(
            "kairux = { version = \"0.0.5\", git = \"https://github.com/kairuxdev/kairux.git\", rev = \"fc5b7a79fa8b8e12b2bee28a6d829ff0c052e847\" }"
        ),
        "{cargo}"
    );
    assert!(
        !cargo.contains("kairux = { version = \"0.0.5\", path ="),
        "{cargo}"
    );
    let manifest = fs::read_to_string(app.join("android/AndroidManifest.xml")).unwrap();
    assert!(
        manifest.contains("android:versionName=\"0.0.0\""),
        "{manifest}"
    );
    // M06.9E canonical secure defaults in generated manifests.
    for attr in [
        "android:allowBackup=\"false\"",
        "android:dataExtractionRules=\"@xml/data_extraction_rules\"",
        "android:debuggable=\"false\"",
        "android:usesCleartextTraffic=\"false\"",
    ] {
        assert!(manifest.contains(attr), "missing {attr} in {manifest}");
    }
    assert!(
        app.join("android/res/xml/data_extraction_rules.xml")
            .is_file(),
        "generated project must ship data_extraction_rules.xml"
    );
    // Esqueleto de assets creado con el proyecto.
    for dir in ["fonts", "images", "icons"] {
        assert!(
            app.join(format!("assets/{dir}/.gitkeep")).is_file(),
            "falta assets/{dir}"
        );
    }
    let manifest = fs::read_to_string(app.join("android/AndroidManifest.xml")).unwrap();
    assert!(manifest.contains("package=\"com.ejemplo.pulso\""));
    assert!(manifest.contains("android:icon=\"@drawable/ic_launcher\""));
    assert!(
        manifest.contains("android:launchMode=\"singleTask\""),
        "{manifest}"
    );
    let source = app.join("lib/src/app.rs");
    fs::write(&source, "cambios del usuario").unwrap();
    assert!(!projects.cli(&["new", "mi-app"]).status.success());
    assert_eq!(fs::read_to_string(source).unwrap(), "cambios del usuario");
}

#[test]
fn new_uses_an_explicit_local_checkout_only_when_requested() {
    let projects = Projects::new();
    let sdk = projects.0.join("sdk");
    fs::create_dir_all(sdk.join("platforms/android")).unwrap();
    fs::create_dir_all(sdk.join("src")).unwrap();
    fs::write(
        sdk.join("Cargo.toml"),
        "[package]\nname = \"kairux\"\nversion = \"0.0.3\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(sdk.join("src/lib.rs"), "").unwrap();
    fs::write(sdk.join("platforms/android/build.sh"), "").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_kairux"))
        .args(["new", "local-app"])
        .current_dir(&projects.0)
        .env("KAIRUX_ROOT", &sdk)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cargo = fs::read_to_string(projects.0.join("local-app/Cargo.toml")).unwrap();
    assert!(cargo.contains("version = \"0.0.3\""), "{cargo}");
    assert!(cargo.contains("path ="), "{cargo}");
    assert!(!cargo.contains("git ="), "{cargo}");
}

#[test]
fn new_generates_only_the_enabled_platform_resources() {
    let projects = Projects::new();

    // Solo android: sin escritorio/desktop; versión y descripción por flags.
    let result = projects.cli(&[
        "new",
        "solo-android",
        "--platforms",
        "android",
        "--description",
        "App \"de prueba\"",
        "--app-version",
        "1.2.3",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let app = projects.0.join("solo-android");
    assert!(app.join("android/AndroidManifest.xml").is_file());
    assert!(!app.join("desktop").exists());
    let config = fs::read_to_string(app.join("kairux.toml")).unwrap();
    assert!(config.contains("platforms = [\"android\"]"), "{config}");
    assert!(config.contains("[android]"), "{config}");
    assert!(!config.contains("[desktop]"), "{config}");
    // Sin escritorio tampoco hay window.rc (KCP.01H): la
    // ventana inicial no se configura en el scaffold.
    let app_rs = fs::read_to_string(app.join("lib/src/app.rs")).unwrap();
    assert!(!app_rs.contains("width = 640"), "{app_rs}");
    assert!(
        !app_rs.contains("include_str!(\"../../desktop/window.rc\")"),
        "{app_rs}"
    );
    assert!(config.contains("version = \"1.2.3\""), "{config}");
    // La descripción se escapa como string TOML válido.
    assert!(
        config.contains("description = \"App \\\"de prueba\\\"\""),
        "{config}"
    );
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(stdout.contains("platforms: android\n"), "{stdout}");
    assert!(stdout.contains("version: 1.2.3"), "{stdout}");
    assert!(
        stdout.contains("description: App \"de prueba\""),
        "{stdout}"
    );
    let cargo = fs::read_to_string(app.join("Cargo.toml")).unwrap();
    assert!(cargo.contains("version = \"1.2.3\""), "{cargo}");
    let manifest = fs::read_to_string(app.join("android/AndroidManifest.xml")).unwrap();
    assert!(
        manifest.contains("android:versionName=\"1.2.3\""),
        "{manifest}"
    );

    // Solo linux: sin recursos android.
    let result = projects.cli(&[
        "new",
        "solo-linux",
        "--id",
        "com.ejemplo.linux",
        "--platforms",
        "linux",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let app = projects.0.join("solo-linux");
    assert!(!app.join("desktop/window.rc").exists());
    assert!(!app.join("android").exists());
    let config = fs::read_to_string(app.join("kairux.toml")).unwrap();
    assert!(config.contains("platforms = [\"linux\"]"), "{config}");
    assert!(!config.contains("[android]"), "{config}");
    assert!(!config.contains("[desktop]"), "{config}");
}

#[test]
fn new_without_arguments_requires_a_terminal_instead_of_blocking() {
    let projects = Projects::new();
    // Sin terminal (stdin no interactivo) el asistente no debe quedarse
    // esperando entrada: falla enseguida indicando el uso directo.
    let output = run_cli_in(&projects.0, &["new"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("requires a terminal"), "{stderr}");
    assert!(stderr.contains("kairux new <path>"), "{stderr}");
    assert!(!projects.0.join("mi-app").exists());
}

#[test]
fn new_rejects_unknown_platforms_without_creating_the_project() {
    let projects = Projects::new();
    let result = projects.cli(&["new", "mi-app", "--platforms", "android,plan9"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Unknown platform: 'plan9'"));
    assert!(!projects.0.join("mi-app").exists());

    // Versión con formato inválido: tampoco se crea el proyecto.
    let result = projects.cli(&["new", "otra-app", "--app-version", "1.0"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Invalid app version '1.0'"));
    assert!(!projects.0.join("otra-app").exists());
}

#[test]
fn run_and_build_reject_platforms_not_enabled_in_kairux_toml() {
    let projects = Projects::new();
    assert!(
        projects
            .cli(&["new", "mi-app", "--platforms", "linux"])
            .status
            .success()
    );
    let app = projects.0.join("mi-app");

    for args in [&["run", "android"][..], &["build", "android"][..]] {
        let output = run_cli_in(&app, args);
        assert!(
            !output.status.success(),
            "{args:?} debió fallar: android no habilitada"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Platform android is not enabled for this project"),
            "{stderr}"
        );
        assert!(stderr.contains("enabled in kairux.toml: linux"), "{stderr}");
    }
}

// The fake SDK pipeline is a shell script, so this scenario runs on
// Unix hosts; Windows exercises the same synchronization rules
// through the remaining cross-platform tests.
#[cfg(unix)]
#[test]
fn build_derives_cargo_and_manifest_from_kairux_toml() {
    let projects = Projects::new();
    assert!(projects.cli(&["new", "mi-app"]).status.success());
    let app = projects.0.join("mi-app");

    // The developer edits only kairux.toml...
    let config_path = app.join("kairux.toml");
    let config = fs::read_to_string(&config_path).unwrap();
    let edited = config
        .replace("com.ejemplo.pulso", "com.ejemplo.nuevo")
        .replace("org.kairux.mi_app", "com.ejemplo.nuevo")
        .replace("Mi App", "Nuevo Título")
        .replace("0.0.0", "2.3.4")
        .replace("version_code = 1", "version_code = 7");
    fs::write(&config_path, edited).unwrap();

    // Fake Android SDK: its output shows the already-synchronized files.
    let sdk = projects.0.join("sdk");
    fs::create_dir_all(sdk.join("platforms/android")).unwrap();
    fs::write(sdk.join("Cargo.toml"), "").unwrap();
    fs::write(
        sdk.join("platforms/android/build.sh"),
        "printf '%s\\n' \"$1\" \"$2\"\ncat Cargo.toml android/AndroidManifest.xml\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_kairux"))
        .args(["run", "android", "--once"])
        .current_dir(&app)
        .env("KAIRUX_ROOT", &sdk)
        .env_remove("ANDROID_SERIAL")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    // Derived Cargo.toml: new version in package and binary.
    assert!(stdout.contains("version = \"2.3.4\""), "{stdout}");
    // Derived manifest: new package, version and label.
    assert!(stdout.contains("package=\"com.ejemplo.nuevo\""), "{stdout}");
    assert!(stdout.contains("android:versionName=\"2.3.4\""), "{stdout}");
    assert!(stdout.contains("android:versionCode=\"7\""), "{stdout}");
    assert!(
        stdout.contains("android:label=\"Nuevo Título\""),
        "{stdout}"
    );

    // Files on disk stay synchronized for later builds.
    let cargo = fs::read_to_string(app.join("Cargo.toml")).unwrap();
    assert!(cargo.contains("version = \"2.3.4\""), "{cargo}");
    let manifest = fs::read_to_string(app.join("android/AndroidManifest.xml")).unwrap();
    assert!(
        manifest.contains("package=\"com.ejemplo.nuevo\""),
        "{manifest}"
    );

    // An invalid config value blocks the build with a clear message,
    // without invoking the pipeline.
    let config = fs::read_to_string(&config_path).unwrap();
    fs::write(&config_path, config.replace("2.3.4", "abc")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kairux"))
        .args(["run", "android", "--once"])
        .current_dir(&app)
        .env("KAIRUX_ROOT", &sdk)
        .env_remove("ANDROID_SERIAL")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Invalid version 'abc' in [app] version"),
        "{stderr}"
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("run\n"));
}

#[test]
fn invalid_package_and_wrong_build_directory_fail_before_building() {
    let projects = Projects::new();
    assert!(
        !projects
            .cli(&["new", "mi-app", "--id", "com.1app"])
            .status
            .success()
    );
    assert!(!projects.0.join("mi-app").exists());
    let result = projects.cli(&["build", "android"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("from the app root"));
    let result = projects.cli(&["run", "android"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("from the app root"));
}

#[cfg(unix)]
#[test]
fn run_passes_the_selected_serial_and_propagates_build_failure() {
    let projects = Projects::new();
    assert!(projects.cli(&["new", "mi-app"]).status.success());
    let sdk = projects.0.join("sdk");
    fs::create_dir_all(sdk.join("platforms/android")).unwrap();
    fs::write(sdk.join("Cargo.toml"), "").unwrap();
    fs::write(
        sdk.join("platforms/android/build.sh"),
        "printf '%s\n' \"$1\" \"$2\"; exit 3\n",
    )
    .unwrap();

    let run = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_kairux"))
            .args(["run", "android"])
            .args(flags)
            .current_dir(projects.0.join("mi-app"))
            .env("KAIRUX_ROOT", &sdk)
            .env("ANDROID_SERIAL", "env-phone")
            .output()
            .unwrap()
    };
    for (flags, serial) in [
        (&["--once"][..], "env-phone"),
        (
            &["--serial", "selected-phone", "--once"][..],
            "selected-phone",
        ),
        (
            &["--once", "--serial", "selected-phone"][..],
            "selected-phone",
        ),
    ] {
        let output = run(flags);
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("run\n{serial}\n")
        );
    }
}

#[cfg(unix)]
#[test]
fn run_without_once_sends_text_updates_without_rebuilding() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let projects = Projects::new();
    assert!(projects.cli(&["new", "mi-app"]).status.success());
    let app = projects.0.join("mi-app");

    let sdk = projects.0.join("sdk");
    fs::create_dir_all(sdk.join("platforms/android")).unwrap();
    fs::write(sdk.join("Cargo.toml"), "").unwrap();
    fs::write(
        sdk.join("platforms/android/build.sh"),
        "printf x >> \"$BUILD_COUNT_FILE\"\n",
    )
    .unwrap();
    fs::write(
        sdk.join("platforms/android/install.sh"),
        "printf 'env-phone\n'\n",
    )
    .unwrap();
    let adb = sdk.join("adb");
    fs::write(&adb, "#!/bin/sh\ncase \"$4\" in\n-T) cat > \"$PATCH_FILE\" ;;\nrun-as) printf ok ;;\n*) exit 2 ;;\nesac\n").unwrap();
    fs::set_permissions(adb, fs::Permissions::from_mode(0o700)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(sdk.clone())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();

    let count_file = projects.0.join("build-count");
    let patch_file = projects.0.join("text-patch");
    let mut child = Command::new(env!("CARGO_BIN_EXE_kairux"))
        .args(["run", "android"])
        .current_dir(&app)
        .env("KAIRUX_ROOT", &sdk)
        .env("ANDROID_SERIAL", "env-phone")
        .env("BUILD_COUNT_FILE", &count_file)
        .env("PATCH_FILE", &patch_file)
        .env("PATH", path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();

    let builds = |count_file: &PathBuf| -> usize {
        fs::read(count_file).map(|bytes| bytes.len()).unwrap_or(0)
    };

    let deadline = Instant::now() + Duration::from_secs(20);
    while builds(&count_file) < 1 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(builds(&count_file), 1, "run debió compilar una primera vez");

    let source = app.join("lib/src/app.rs");
    let mut content = fs::read_to_string(&source).unwrap();
    let marker = ".text(\"";
    let start = content.rfind(marker).unwrap() + marker.len();
    let end = start + content[start..].find("\")").unwrap();
    let expected = format!("{}\tTexto actualizado", &content[start..end]);
    content.replace_range(start..end, "Texto actualizado");
    fs::write(&source, content).unwrap();

    while fs::read_to_string(&patch_file).ok().as_deref() != Some(&expected)
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(fs::read_to_string(patch_file).unwrap(), expected);
    assert_eq!(builds(&count_file), 1, "guardar texto no debe recompilar");
}

#[test]
fn unknown_platform_lists_the_supported_ones() {
    let projects = Projects::new();
    assert!(projects.cli(&["new", "mi-app"]).status.success());
    let app = projects.0.join("mi-app");

    let output = run_cli_in(&app, &["run", "plan9"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Unknown platform: 'plan9'"), "{stderr}");
    assert!(
        stderr.contains("android, linux, ios, windows, macos (alias mac)"),
        "{stderr}"
    );
}

#[test]
fn ios_is_recognized_but_reports_its_host_as_pending() {
    let projects = Projects::new();
    // Con ios habilitada en la configuración base, el error es el host pendiente.
    assert!(
        projects
            .cli(&["new", "mi-app", "--platforms", "ios,android"])
            .status
            .success()
    );
    let app = projects.0.join("mi-app");

    for args in [["run", "ios"], ["build", "ios"]] {
        let output = run_cli_in(&app, &args);
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("ios platform is not available yet"),
            "{stderr}"
        );
        assert!(stderr.contains("iOS host"), "{stderr}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn desktop_platforms_require_the_matching_host() {
    let projects = Projects::new();
    // Habilitadas en la config base: el bloqueo ya no es la configuración,
    // sino el host (en Linux no se puede compilar/ejecutar macOS/Windows).
    assert!(
        projects
            .cli(&["new", "mi-app", "--platforms", "mac,windows,linux"])
            .status
            .success()
    );
    let app = projects.0.join("mi-app");

    // En un host Linux, macos/mac/windows deben fallar con un mensaje claro.
    for args in [
        &["run", "macos"][..],
        &["run", "mac"][..],
        &["build", "windows"][..],
    ] {
        let output = run_cli_in(&app, args);
        assert!(
            !output.status.success(),
            "{args:?} debió fallar fuera de su host"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("requires a"), "{stderr}");
        assert!(stderr.contains("cross-compilation"), "{stderr}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn desktop_build_and_run_once_delegate_to_cargo_on_this_host() {
    use std::os::unix::fs::PermissionsExt;

    let projects = Projects::new();
    assert!(projects.cli(&["new", "mi-app"]).status.success());
    let app = projects.0.join("mi-app");

    // Cargo falso: registra sus argumentos y crea un ejecutable trivial.
    let fakebin = projects.0.join("fakebin");
    fs::create_dir(&fakebin).unwrap();
    let cargo = fakebin.join("cargo");
    fs::write(
        &cargo,
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$CARGO_LOG\"\nprintf 'opt=%s\\n' \"${CARGO_PROFILE_DEV_OPT_LEVEL:-unset}\" >> \"$CARGO_LOG\"\n\
         mkdir -p target/debug target/release\n\
         printf '#!/bin/sh\\necho app-ejecutada\\n' > target/debug/mi-app\n\
         printf '#!/bin/sh\\necho app-ejecutada\\n' > target/release/mi-app\n\
         chmod +x target/debug/mi-app target/release/mi-app\n",
    )
    .unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();

    // Fake rustc respuestas --version (preflight coherente).
    let rustc = fakebin.join("rustc");
    fs::write(
        &rustc,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'rustc 1.100.0 (fake 2026-01-01)'; exit 0; fi\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&rustc, fs::Permissions::from_mode(0o755)).unwrap();
    // El cargo falso tambien responde --version sin registrar.
    let cargo_script = fs::read_to_string(&cargo).unwrap();
    fs::write(
        &cargo,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'cargo 1.100.0 (fake)'; exit 0; fi\n{}",
            cargo_script
                .lines()
                .skip(1)
                .collect::<Vec<_>>()
                .join("\n")
        ),
    )
    .unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();

    let cargo_log = projects.0.join("cargo.log");
    let path = format!(
        "{}:{}",
        fakebin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // Isolate CARGO_HOME/RUSTUP_HOME so coherent-pair
    // resolution (cargo-home shims first) cannot bypass
    // the fake cargo on PATH.
    let empty_cargo_home = projects.0.join("empty-cargo-home");
    fs::create_dir(&empty_cargo_home).unwrap();
    let empty_rustup_home = projects.0.join("empty-rustup-home");
    fs::create_dir(&empty_rustup_home).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_kairux"))
            .args(args)
            .current_dir(&app)
            .env_remove("KAIRUX_ROOT")
            .env_remove("ANDROID_SERIAL")
            .env("CARGO_HOME", &empty_cargo_home)
            .env("RUSTUP_HOME", &empty_rustup_home)
            .env("PATH", &path)
            .env("CARGO_LOG", &cargo_log)
            .output()
            .unwrap()
    };

    // build linux → cargo build --release (empaquetado release).
    let output = run(&["build", "linux"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let log = fs::read_to_string(&cargo_log).unwrap();
    assert!(log.lines().any(|line| line == "build --release"), "{log}");

    // run linux --once → cargo build (debug) + ejecutar el binario.
    let output = run(&["run", "linux", "--once"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("app-ejecutada"),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let log = fs::read_to_string(&cargo_log).unwrap();
    assert!(log.lines().any(|line| line == "build"), "{log}");
    assert!(log.lines().any(|line| line == "opt=2"), "{log}");
}

#[test]
fn release_contract_projection_matches_the_canonical_framework_contract() {
    // The authoritative compatibility record is `release.toml` in the
    // framework repository. CI always sets KAIRUX_RELEASE_TOML to a
    // checkout of the pinned revision, so verification there can never
    // silently become a no-op; standalone development compares against
    // a sibling framework checkout when one is present.
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let contract_path = match std::env::var_os("KAIRUX_RELEASE_TOML") {
        Some(path) => {
            let path = PathBuf::from(path);
            assert!(
                path.is_file(),
                "KAIRUX_RELEASE_TOML must point to an existing release.toml: {}",
                path.display()
            );
            path
        }
        None => {
            let sibling = manifest_dir
                .parent()
                .map(|parent| parent.join("kairux").join("release.toml"));
            match sibling {
                Some(path) if path.is_file() => path,
                _ => return,
            }
        }
    };
    let contract = fs::read_to_string(&contract_path).unwrap();
    let field = |name: &str| {
        contract
            .lines()
            .find_map(|line| line.trim().strip_prefix(name))
            .and_then(|rest| rest.trim().strip_prefix('='))
            .map(|value| value.trim().trim_matches('"').to_string())
            .unwrap_or_else(|| panic!("release.toml is missing {name}"))
    };
    let main_rs = fs::read_to_string(manifest_dir.join("src/main.rs")).unwrap();
    let cargo_toml = fs::read_to_string(manifest_dir.join("Cargo.toml")).unwrap();
    let (version, revision) = (field("framework_version"), field("framework_revision"));
    assert!(
        main_rs.contains(&format!("const SDK_VERSION: &str = \"{version}\"")),
        "CLI SDK_VERSION diverges from release.toml"
    );
    assert!(
        main_rs.contains(&format!("const SDK_REV: &str = \"{revision}\"")),
        "CLI SDK_REV diverges from release.toml"
    );
    assert!(
        main_rs.contains(&format!(
            "const TEMPLATE_SCHEMA: u32 = {}",
            field("template_schema")
        )),
        "CLI TEMPLATE_SCHEMA diverges from release.toml"
    );
    assert!(
        cargo_toml.contains(&format!("rev = \"{revision}\""))
            && cargo_toml.contains(&format!("version = \"{version}\"")),
        "CLI Cargo.toml dependency diverges from release.toml"
    );
    // The canonical release.toml pair (KCP.01I, 0.0.5):
    // CLI version equals compatible_cli_version exactly.
    let compatible = field("compatible_cli_version");
    assert!(
        compatible == env!("CARGO_PKG_VERSION"),
        "compatible_cli_version {compatible} vs CLI {}",
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(field("minimum_rust_version"), "1.88");
}

#[test]
fn version_reports_the_installed_cli_without_a_project() {
    let projects = Projects::new();
    for command in ["version", "--version", "-V", "-v"] {
        let result = projects.cli(&[command]);
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8_lossy(&result.stdout).trim(),
            concat!("kairux ", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn help_topics_and_command_help_are_available() {
    let projects = Projects::new();
    for (args, expected) in [
        (vec!["help"], "kairux migrate [path]"),
        (vec!["help", "new"], "kairux new <path>"),
        (vec!["new", "--help"], "kairux new <path>"),
        (vec!["build", "--help"], "kairux build <platform>"),
        (vec!["run", "-h"], "kairux run <platform>"),
        (vec!["version", "--help"], "kairux version"),
        (vec!["migrate", "help"], "kairux migrate"),
    ] {
        let result = projects.cli(&args);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(stdout.contains(expected), "{args:?}: {stdout}");
    }
    let unknown_topic = projects.cli(&["help", "nope"]);
    assert!(!unknown_topic.status.success());
    assert!(String::from_utf8_lossy(&unknown_topic.stderr).contains("Unknown help topic"));
    // There is intentionally no automatic self-update command: a CLI
    // update must come through the documented Cargo installation.
    let update = projects.cli(&["update"]);
    assert!(!update.status.success());
    assert!(String::from_utf8_lossy(&update.stderr).contains("Invalid command"));
}

#[test]
fn migrate_pins_a_legacy_project_without_touching_sources() {
    let projects = Projects::new();
    let app = projects.0.join("mi-app");
    fs::create_dir_all(app.join("lib/src")).unwrap();
    fs::write(app.join("lib/main.rs"), "fn main() {}\n").unwrap();
    let source = "// user code stays untouched\n";
    fs::write(app.join("lib/src/app.rs"), source).unwrap();
    fs::write(
        app.join("Cargo.toml"),
        "[package]\nname = \"mi-app\"\nversion = \"1.2.3\"\nedition = \"2024\"\npublish = false\n\n[[bin]]\nname = \"mi-app\"\npath = \"lib/main.rs\"\n\n[dependencies]\nkairux = { path = \"C:\\\\Users\\\\A B\\\\kairux\" }\n",
    )
    .unwrap();
    fs::write(
        app.join("kairux.toml"),
        "schema = 2\nplatforms = [\"linux\"]\n\n[app]\nname = \"mi-app\"\nversion = \"1.2.3\"\n\n[packages]\nkairux = { version = \"0.1.0\", path = \"C:\\\\Users\\\\A B\\\\kairux\" }\n",
    )
    .unwrap();

    let result = Command::new(env!("CARGO_BIN_EXE_kairux"))
        .arg("migrate")
        .current_dir(&app)
        .env_remove("KAIRUX_ROOT")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let cargo = fs::read_to_string(app.join("Cargo.toml")).unwrap();
    assert!(
        cargo.contains("rev = \"fc5b7a79fa8b8e12b2bee28a6d829ff0c052e847\""),
        "{cargo}"
    );
    assert!(cargo.contains("version = \"0.0.5\""), "{cargo}");
    assert!(!cargo.contains("C:"), "{cargo}");
    assert!(cargo.contains("version = \"1.2.3\""), "{cargo}");
    assert_eq!(
        fs::read_to_string(app.join("lib/src/app.rs")).unwrap(),
        source
    );
    let config = fs::read_to_string(app.join("kairux.toml")).unwrap();
    assert!(
        config.contains("rev = \"fc5b7a79fa8b8e12b2bee28a6d829ff0c052e847\""),
        "{config}"
    );

    let again = Command::new(env!("CARGO_BIN_EXE_kairux"))
        .arg("migrate")
        .current_dir(&app)
        .env_remove("KAIRUX_ROOT")
        .output()
        .unwrap();
    assert!(again.status.success());
    assert!(
        String::from_utf8_lossy(&again.stdout).contains("already pinned"),
        "{}",
        String::from_utf8_lossy(&again.stdout)
    );
}

/// The templates are plain text to this crate, so only a real build
/// shows that they match the framework revision that projects pin.
/// It needs no network: this crate depends on the same revision.
#[test]
fn a_new_project_builds_and_runs_against_the_pinned_framework() {
    let projects = Projects::new();
    let created = projects.cli(&["new", "mi-app", "--id", "com.ejemplo.pulso"]);
    assert!(created.status.success());
    let app = projects.0.join("mi-app");
    let main = app.join("lib/main.rs");
    let generated = fs::read_to_string(&main).unwrap();
    let smoke = r#"
#[test]
fn it_starts_and_counts() {
    use kairux::{Application, Runtime, widgets::SemanticsAction};
    let app = app::App::new();
    let mut runtime = Runtime::new(app.config().unwrap(), app).unwrap();
    let find = |runtime: &Runtime<app::App>, label: &str| {
        let nodes = runtime.semantics_tree();
        nodes.iter().find(|n| n.label.as_deref() == Some(label)).map(|n| n.id)
    };
    runtime.render().unwrap();
    assert!(find(&runtime, "Clicks: 0").is_some());
    let button = find(&runtime, "Increment").unwrap();
    runtime.perform_semantics_action(button, SemanticsAction::Activate);
    runtime.flush().unwrap();
    runtime.render().unwrap();
    assert!(find(&runtime, "Clicks: 1").is_some());
}
"#;
    fs::write(&main, generated + smoke).unwrap();
    let result = Command::new(env!("CARGO"))
        .args(["test", "--offline"])
        .current_dir(&app)
        .env("CARGO_TARGET_DIR", env!("CARGO_TARGET_TMPDIR"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
