use kairux::prelude::*;

const INCREMENT: ButtonId = ButtonId(1);

#[derive(Clone)]
struct CounterController {
    count: Signal<u32>,
}

#[derive(Default)]
struct SettingsController {
    notifications_enabled: bool,
}

struct SettingsBinding;

impl Bindings for SettingsBinding {
    fn dependencies(&self, registry: &mut ServiceRegistry) {
        registry.put(SettingsController {
            notifications_enabled: true,
        });
    }
}

pub(crate) struct App {
    config: AppConfig,
    counter: CounterController,
}

impl App {
    pub(crate) fn new() -> Self {
        let config: AppConfig = include_str!("../../app.rc")
            .parse()
            .expect("generated app.rc must contain valid startup settings");
        Self {
            config,
            counter: CounterController {
                count: Signal::new(0),
            },
        }
    }

    fn pages() -> Vec<GetPage> {
        vec![
            GetPage::new("/", |ctx, get| {
                let get = get.clone();
                let counter = ctx
                    .service::<Signal<u32>>()
                    .expect("App::services registers the counter");
                let count = ctx.observe(&counter);
                let key = ctx.local_key("counter-actions");
                ctx.state::<()>(&key, || ());
                let action = counter.clone();
                ctx.bind_button(INCREMENT, key, move |_: &mut ()| {
                    action.update(|value| *value = value.saturating_add(1));
                    true
                });
                Scaffold::new(
                    Center::new(
                        Column::new()
                            .spacing(16)
                            .child(Text::new(format!("Clicks: {count}")))
                            .child(Button::new("Increment").id(INCREMENT))
                            .child(
                                Button::new("Settings")
                                    .callback(ctx, "home-settings", move || get.to_named("/settings")),
                            ),
                    )
                    .build(),
                )
                .title("__TITLE__")
                .build(ctx.theme())
            }),
            GetPage::new("/settings", |ctx, get| {
                let get = get.clone();
                let settings = ctx
                    .service::<SettingsController>()
                    .expect("SettingsBinding registers the controller");
                let enabled = settings.notifications_enabled;
                Scaffold::new(
                    Center::new(
                        Column::new()
                            .spacing(12)
                            .child(ctx.theme().text("Settings"))
                            .child(Text::new(format!("Notifications: {enabled}")))
                            .child(Button::new("Back").callback(ctx, "settings-back", move || get.back())),
                    )
                    .build(),
                )
                .title("Settings")
                .build(ctx.theme())
            })
            .binding(SettingsBinding),
        ]
    }

    fn root(&self, ctx: &mut BuildContext) -> View {
        RouterHost::new(Self::pages(), self.config.initial_route())
            .key(ctx.local_key("app-router"))
            .build_with_context(ctx)
    }
}

impl Application for App {
    fn config(&self) -> std::io::Result<AppConfig> {
        Ok(self.config.clone())
    }

    fn services(&self, registry: &mut ServiceRegistry) {
        registry.put(self.counter.count.clone());
    }

    fn build(&self, theme: &MaterialTheme) -> View {
        let mut store = kairux::widgets::StateStore::default();
        let mut ctx = BuildContext::new(&mut store);
        ctx.set_theme(theme.clone());
        self.root(&mut ctx)
    }

    fn build_with_context(&self, _theme: &MaterialTheme, ctx: &mut BuildContext) -> View {
        self.root(ctx)
    }

    fn save_reload_state(&self) -> Option<Vec<u8>> {
        Some(self.counter.count.get().to_le_bytes().to_vec())
    }

    fn restore_reload_state(&mut self, bytes: &[u8]) {
        if let Ok(bytes) = <[u8; 4]>::try_from(bytes) {
            self.counter.count.set(u32::from_le_bytes(bytes));
        }
    }
}
