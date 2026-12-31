// Without this Windows opens a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod app;
mod bars;
mod brand;
mod dialog;
mod graph;
mod icons;
mod log;
mod motion;
mod session;
mod settings;
mod stretches;
mod theme;
mod widgets;

use eframe::{egui, egui_wgpu, wgpu};

/// Usage: `lagtective [HOST | LOG]`. With a host it starts right away, and with
/// the file of a log it shows that.
fn main() -> eframe::Result {
    let host = std::env::args().nth(1);
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("com.lani78.Lagtective")
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([420.0, 660.0])
            .with_icon(icon()),
        ..Default::default()
    };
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
        Box::new(|cc| Ok(Box::new(app::App::new(cc, host)))),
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
