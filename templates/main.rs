#[path = "src/app.rs"]
mod app;

fn main() -> std::io::Result<()> {
    kairux::run_app(app::App::new())
}
