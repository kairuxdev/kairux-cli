use kairux::{
    ButtonId, State, View,
    app::{AppConfig, Application},
    material::{MaterialApp, MaterialTheme, Scaffold},
    widgets::{AppBar, Center, Column},
};

const INCREMENT: ButtonId = ButtonId(1);

pub(crate) struct App {
    count: State<u32>,
}

impl App {
    pub(crate) fn new() -> Self {
        Self {
            count: State::new(0),
        }
    }
}

impl Application for App {
    fn config(&self) -> std::io::Result<AppConfig> {
        // El titulo y la ventana son decisiones de esta app en codigo:
        // con plataformas de escritorio habilitadas, las dimensiones van
        // en el fichero de plataforma desktop/window.rc (incluido abajo);
        // sin escritorio se usan valores iniciales en el propio codigo.
        concat!(
            "title = __TITLE__\ntheme = light\nfont = roboto\n",
            __WINDOW_CONFIG__
        )
        .parse()
    }

    fn build(&self, theme: &MaterialTheme) -> View {
        MaterialApp::new(theme).build(|theme| {
            let content = Center::new(
                Column::new()
                    .spacing(16)
                    .child(theme.text(self.live_value("count").unwrap_or_default()))
                    .child(theme.filled_tonal_button(ButtonId(1), "Sumar"))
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
        Some(self.count.get().to_le_bytes().to_vec())
    }

    fn live_value(&self, name: &str) -> Option<String> {
        (name == "count").then(|| format!("Clics: {}", self.count.get()))
    }

    fn restore_reload_state(&mut self, bytes: &[u8]) {
        if let Ok(bytes) = <[u8; 4]>::try_from(bytes) {
            self.count.set(u32::from_le_bytes(bytes));
        }
    }

    fn on_click(&mut self, id: ButtonId) {
        if id == INCREMENT {
            self.count.update(|count| count.saturating_add(1));
        }
    }
}
