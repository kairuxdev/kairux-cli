#[path = "src/app.rs"]
mod app;

fn main() -> std::io::Result<()> {
    kairux::App::new(app::App::new()).run()
}
