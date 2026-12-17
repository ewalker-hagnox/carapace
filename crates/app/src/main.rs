// Release builds open no console window on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod backend;
mod connect;
mod editor;
mod external;
mod files;
mod http;
mod i18n;
mod keys;
mod manage;
mod model;
mod settings;
mod shell;
mod terminal;
mod theme;
mod ui;

fn main() {
    // Release builds keep dependencies at warn: some quote endpoints or certificate names.
    let default = if cfg!(debug_assertions) {
        "info"
    } else {
        "warn,carapace_core=info,carapace_app=info"
    };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default)).init();

    let backend = match backend::Backend::start() {
        Ok(backend) => backend,
        Err(e) => {
            log::error!("cannot start: {e}");
            std::process::exit(1);
        }
    };

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.set_global(backend);
            settings::init(cx);
            i18n::init(cx);
            theme::init(cx);
            model::init(cx);
            connect::init(cx);
            shell::init(cx);
            terminal::init(cx);
            files::init(cx);
            http::init(cx);
            editor::init(cx);
            external::init(cx);
            shell::open_main_window(cx);
        });
}
