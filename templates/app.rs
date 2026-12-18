use kairux::prelude::*;
use kairux::AppBar;

const INCREMENT: ButtonId = ButtonId(1);

pub(crate) struct App {
    count: u32,
}

impl App {
    pub(crate) fn new() -> Self {
        Self { count: 0 }
    }
}

impl Application for App {
    fn config(&self) -> std::io::Result<AppConfig> {
        // Preference-only startup configuration (KCP.01H):
        // no width/height/scale keys, so the native host
        // resolves the actual surface size and effective
        // density. Add explicit size/scale preferences here
        // only when the application deliberately wants them.
        "title = __TITLE__\ntheme = light\nfont = roboto\n".parse()
    }

    fn build(&self, theme: &MaterialTheme) -> View {
        MaterialApp::new(theme).build(|theme| {
            let content = Center::new(
                Column::new()
                    .spacing(16)
                    .child(theme.text(self.live_value("count").unwrap_or_default()))
                    .child(theme.filled_tonal_button(ButtonId(1), "Increment"))
                    .build(),
            )
            .build();
            Scaffold::new(content).app_bar(
                AppBar::new()
                    .height(32)
                    .title(theme.text("__TITLE__"))
                    .build(),
            )
        })
    }

    fn save_reload_state(&self) -> Option<Vec<u8>> {
        Some(self.count.to_le_bytes().to_vec())
    }

    fn live_value(&self, name: &str) -> Option<String> {
        (name == "count").then(|| format!("Clicks: {}", self.count))
    }

    fn restore_reload_state(&mut self, bytes: &[u8]) {
        if let Ok(bytes) = <[u8; 4]>::try_from(bytes) {
            self.count = u32::from_le_bytes(bytes);
        }
    }

    fn on_click(&mut self, id: ButtonId) {
        if id == INCREMENT {
            self.count = self.count.saturating_add(1);
        }
    }
}
