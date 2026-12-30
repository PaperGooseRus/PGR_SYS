mod background;
mod environments;
mod tools;
mod path;
mod workspace;
mod state;
mod runs;
mod workspace_ui;

fn main() -> eframe::Result<()> {
    use eframe::egui::ViewportBuilder;

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Dev Workspace",
        options,
        Box::new(|cc| Ok(Box::new(workspace_ui::App::new(cc)))),
    )
}
