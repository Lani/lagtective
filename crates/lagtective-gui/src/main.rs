// Without this Windows opens a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod app;
mod background;
mod bars;
mod brand;
mod dialog;
mod graph;
mod icons;
mod instance;
mod keys;
mod library;
mod log;
mod motion;
mod panel;
mod recordings;
mod session;
mod settings;
mod sound;
mod stretches;
mod theme;
mod tray;
mod verdict;
mod widgets;

use eframe::{egui, egui_wgpu, wgpu};

use instance::{Start, Wish};

/// How the system knows the app.
pub const APP_ID: &str = "com.lani78.Lagtective";

/// Usage: `lagtective [HOST | LOG]`. With a host it starts right away, and with
/// the file of a log it shows that. If it is running already, that one does it.
fn main() -> eframe::Result {
    let argument = std::env::args().nth(1);
    // Not for users: see `game`.
    if argument.as_deref() == Some(background::TRAY) {
        background::run();
        return Ok(());
    }
    let begin = if argument.as_deref() == Some(background::RESUME) {
        app::Begin::Resume
    } else {
        let wish = Wish::new(argument);
        match instance::start(wish.clone()) {
            Start::First(listener) => app::Begin::Fresh(listener, wish),
            Start::Told => return Ok(()),
        }
    };
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id(APP_ID)
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([420.0, 660.0])
            .with_icon(icon()),
        ..Default::default()
    };
    if std::env::var_os("LAGTECTIVE_DATA").is_some() {
        options.persistence_path = recordings::data_dir().map(|dir| dir.join("app.ron"));
    }
    // By default Vulkan comes first, but Windows machines do not reliably have
    // a working driver for it: Intel's has crashed under this app.
    if cfg!(windows)
        && wgpu::Backends::from_env().is_none()
        && let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup
    {
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
    }
    eframe::run_native(
        "Lagtective",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, begin)))),
    )
}

/// Made from the drawings in `assets/icon`, see DESIGN.md.
fn icon() -> egui::IconData {
    // Windows scales this down to the title bar and the taskbar, where only the
    // simpler drawing is clear.
    let png: &[u8] = if cfg!(windows) {
        include_bytes!("../assets/icon/lagtective-small.png")
    } else {
        include_bytes!("../assets/icon/lagtective.png")
    };
    eframe::icon_data::from_png_bytes(png).expect("the icon is a PNG")
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_window_icon_can_be_read() {
        assert_eq!(super::icon().width, 256);
    }
}
