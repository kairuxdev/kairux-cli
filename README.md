# kairux-cli

CLI de proyectos de Kairux: el binario `kairux` (`new` / `build` /
`run`). Es un repositorio propio, separado de la librería `kairux`:
se compila, prueba e instala por su cuenta.

Layout por defecto (repos hermanos):

```text
../kairux/       librería + hosts de plataforma + pipeline Android
../kairux-cli/   este repo (CLI)
../kairux-ejemplos/  ejemplos y banco de pruebas
```

```bash
# Instalar el binario `kairux` en ~/.cargo/bin
cargo install --path .

# Desarrollo / pruebas de este crate
cargo run -- --help
cargo test
```

El CLI depende de `kairux` por path (`../kairux`) solo para
`kairux::live_layout` (el parcheo en vivo de `kairux run android`);
el resto es biblioteca estándar de Rust más invocaciones a `cargo`,
`adb` y los scripts `platforms/android/` del checkout de `kairux`.

Para compilar o instalar este crate hace falta el checkout de
`kairux` en `../kairux`: la dependencia por path se resuelve al
compilar y `KAIRUX_ROOT` no la sustituye. En otro layout, clona
ambos repos uno junto al otro o ajusta esa ruta en `Cargo.toml`
antes de compilar.

En tiempo de ejecución, sin `KAIRUX_ROOT`, el CLI usa el checkout
de Kairux donde se compiló (horneado al compilar). Si mueves los
checkouts después de instalarlo, define `KAIRUX_ROOT` con la ruta
al checkout de `kairux` o reinstala.

El uso completo (`new`, plataformas, firma Android, hot reload) está
en el README del repo `kairux`, sección «Crear una app con el CLI»
(`../kairux/README.md`).
