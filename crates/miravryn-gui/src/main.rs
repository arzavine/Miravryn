#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod artwork;
mod backend;
mod chrome;
mod connectivity;
mod folder;
mod optics;
mod profile;
mod style;
mod views;

const LAUNCHER_SIZE: iced::Size = iced::Size::new(1080.0, 646.0);

fn main() -> iced::Result {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--session-worker")
    {
        backend::worker();
        return Ok(());
    }

    use app::Launcher;
    let icon = backend::image_rgba(include_bytes!("../../../logo.png"))
        .and_then(|(width, height, rgba)| iced::window::icon::from_rgba(rgba, width, height).ok());
    iced::application(Launcher::boot, Launcher::update, Launcher::view)
        .title(Launcher::title)
        .theme(Launcher::theme)
        .style(Launcher::window_style)
        .subscription(Launcher::subscription)
        .default_font(style::REGULAR)
        .window(iced::window::Settings {
            size: LAUNCHER_SIZE,
            min_size: Some(iced::Size::new(800.0, 560.0)),
            position: iced::window::Position::Centered,
            icon,
            exit_on_close_request: false,
            ..Default::default()
        })
        .run()
}
