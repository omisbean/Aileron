#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use aileron::hw::Hardware;
use egui::{ViewportBuilder, vec2};

fn hardware() -> Box<dyn Hardware> {
    #[cfg(windows)]
    if !has("--sample") {
        return Box::new(aileron::win::Laptop::default());
    }
    Box::new(aileron::hw::Sim::default())
}

#[cfg(windows)]
fn has(arg: &str) -> bool {
    std::env::args().any(|a| a == arg)
}

fn view() -> ViewportBuilder {
    ViewportBuilder::default().with_title("Aileron").with_inner_size(vec2(1180.0, 720.0)).with_min_inner_size(vec2(1080.0, 660.0)).with_decorations(false).with_transparent(cfg!(windows))
}

/// Without arguments this becomes the tray, which starts itself again with `--window` for the window.
/// That way the window's memory is gone once it closes.
#[cfg(windows)]
fn main() {
    let window = has("--window") || has("--sample");
    aileron::log::start(if window { "window" } else { "tray" });
    if window { aileron::window::run(view(), hardware()) } else { aileron::tray::run(!has("--tray")) }
}

/// Elsewhere there is only the window, with sample readings.
#[cfg(not(windows))]
fn main() -> eframe::Result {
    use aileron::{app::{App, Seen}, config};
    struct Preview(App);
    impl eframe::App for Preview {
        fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
            self.0.back()
        }
        fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
            self.0.tick(Seen::InFront);
            self.0.draw(ui);
            if let Some(d) = self.0.rest(Seen::InFront) {
                ui.ctx().request_repaint_after(d);
            }
        }
        fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
            self.0.close(false);
        }
    }
    eframe::run_native("Aileron", eframe::NativeOptions { viewport: view(), ..Default::default() }, Box::new(|cc| {
        let ctx = cc.egui_ctx.clone();
        Ok(Box::new(Preview(App::new(&cc.egui_ctx, config::file(), hardware(), Box::new(move || ctx.request_repaint())))))
    }))
}
