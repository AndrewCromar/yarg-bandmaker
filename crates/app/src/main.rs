#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod news;
mod queue;

fn main() -> eframe::Result {
    chartmaker::stand_in();
    chartmaker::carry_over();
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon.png")).unwrap_or_default();
    let viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Chartmaker")
        .with_icon(icon)
        .with_app_id("yarg-chartmaker")
        .with_inner_size([860.0, 600.0])
        .with_min_inner_size([720.0, 480.0]);
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    // The window library can't receive dropped files on Wayland yet, so go
    // through XWayland when it's there.
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) {
        use winit::platform::x11::EventLoopBuilderExtX11;
        options.event_loop_builder = Some(Box::new(|builder| {
            builder.with_x11();
        }));
    }
    // Songs can also be given on the command line, or with "Open with".
    let songs = std::env::args_os().skip(1).map(Into::into).collect();
    let result = eframe::run_native("yarg-chartmaker", options, Box::new(|cc| Ok(Box::new(app::App::new(cc, songs)))));
    if let Err(why) = &result {
        // Without this it would seem like nothing happened at all.
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Chartmaker")
            .set_description(format!(
                "Chartmaker couldn't open its window. Installing the newest driver for your graphics card usually fixes this.\n\n{why}"
            ))
            .show();
    }
    result
}
