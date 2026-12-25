// Without this Windows opens a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bars;
mod graph;
mod icons;
mod log;
mod motion;
mod session;
mod stretches;
mod theme;
mod widgets;

use eframe::{egui, egui_wgpu, wgpu};

/// Usage: `ping-gui [HOST | LOG]`. With a host it starts right away, and with
/// the file of a log it shows that.
fn main() -> eframe::Result {
    let host = std::env::args().nth(1);
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("ping-tool")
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
        "Ping",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, host)))),
    )
}

/// A dot with its echo, drawn here so there is no image file to keep.
fn icon() -> egui::IconData {
    const SIZE: usize = 128;
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
    let cover = |distance: f32| (0.5 - distance).clamp(0.0, 1.0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let p = egui::vec2(x as f32, y as f32) - egui::Vec2::splat(SIZE as f32 / 2.0 - 0.5);
            // Rounded square.
            let q = p.abs() - egui::Vec2::splat(60.0 - 28.0);
            let outside = q.max(egui::Vec2::ZERO).length() + q.max_elem().min(0.0) - 28.0;
            let r = p.length();
            let ring = |radius: f32, width: f32| cover((r - radius).abs() - width / 2.0);
            let light = cover(r - 13.0)
                .max(ring(27.0, 6.0) * 0.6)
                .max(ring(43.0, 5.0) * 0.28);
            for (back, front) in [(0x10, 0x41), (0x19, 0xDF), (0x1C, 0xCF)] {
                rgba.push(egui::lerp(back as f32..=front as f32, light) as u8);
            }
            rgba.push((cover(outside) * 255.0) as u8);
        }
    }
    egui::IconData {
        rgba,
        width: SIZE as u32,
        height: SIZE as u32,
    }
}
