//! Native offline Inbox rendering evidence using exact Serein MessagingUi, no service adapters.
use eframe::egui;
use std::{path::PathBuf, sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver}}, time::{Duration, Instant}};

struct Preview {
    view: ui::MessagingUi,
    state: client_core::State,
    destination: PathBuf,
    request: Option<egui::accesskit::NodeId>,
    stage: u8,
    frames: u32,
    mention: bool,
    clicked: bool,
    started: Instant,
    receiver: Option<Receiver<Arc<egui::ColorImage>>>,
    saved: Arc<AtomicBool>,
}
impl eframe::App for Preview {
    fn persist_egui_memory(&self) -> bool { false }
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(target_node) = self.request.take() {
            raw.events.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click, target_tree: egui::accesskit::TreeId::ROOT, target_node, data: None,
            }));
            self.clicked = true;
        }
    }
    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        if self.receiver.is_some() {return;}
        let find = |label: &str| output.platform_output.accesskit_update.as_ref()?.nodes.iter().find(|(_, node)| node.label() == Some(label) && node.supports_action(egui::accesskit::Action::Click) && !node.is_disabled()).map(|(id, _)| *id);
        let opener = ui::i18n::translate("inbox-title");
        let mentions = ui::i18n::translate("inbox-mentions");
        if self.stage == 0 && !self.clicked {
            if let Some(id) = find(&opener) { self.request = Some(id); self.stage = 1; }
        } else if self.stage == 1 && self.clicked {
            if let Some(id) = find(&mentions) {
                if self.mention { self.request = Some(id); }
                self.stage = 2;
                self.frames = 0;
            }
        }
        if self.stage == 2 && self.frames >= 4 && self.request.is_none() {
            let (sender, receiver) = mpsc::sync_channel(1);
            self.receiver = Some(receiver);
            let wake = ctx.clone();
            ctx.request_screenshot(move |image| { let _ = sender.try_send(image); wake.request_repaint(); });
        }
    }
    fn ui(&mut self, frame: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = frame.ctx().clone();
        ui::design::paint_backdrop(&ctx);
        // Render actual UI and discard effects; no host transport is instantiated.
        let _commands = self.view.show(frame, &mut self.state);
        self.frames += 1;
        if let Some(image) = self.receiver.as_ref().and_then(|r| r.try_recv().ok()) {
            let [w,h] = image.resolution();
            let bytes: Vec<u8> = image.pixels().iter().flat_map(|pixel| pixel.to_srgba_unmultiplied()).collect();
            image::RgbaImage::from_raw(w as u32,h as u32,bytes).unwrap().save(&self.destination).unwrap();
            self.saved.store(true, Ordering::Relaxed);
            println!("Saved actual native Serein UI framebuffer {w}x{h}: {}", self.destination.display());
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.started.elapsed() > Duration::from_secs(30) {
            eprintln!("Inbox activation / framebuffer timed out at stage {} frame {}", self.stage,self.frames);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(80));
    }
}
fn main() -> Result<(), eframe::Error> {
    let args: Vec<_> = std::env::args().collect();
    let light = args.iter().any(|a| a=="--light");
    let mention = args.iter().any(|a| a=="--mentions");
    let destination = PathBuf::from(args.iter().find_map(|a| a.strip_prefix("--out=")).unwrap_or("inbox.png"));
    let saved = Arc::new(AtomicBool::new(false));
    let capture_saved = Arc::clone(&saved);
    eframe::run_native("Serein • synthetic offline Inbox", eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.,800.]).with_decorations(false),
        renderer: eframe::Renderer::Wgpu, persist_window:false, ..Default::default()
    }, Box::new(move |cc| {
        ui::fonts::install(&cc.egui_ctx);
        ui::emoji::install(&cc.egui_ctx);
        ui::design::apply(&cc.egui_ctx);
        cc.egui_ctx.enable_accesskit();
        cc.egui_ctx.set_theme(if light {egui::ThemePreference::Light} else {egui::ThemePreference::Dark});
        let mut view = ui::MessagingUi::default();
        view.language = ui::i18n::Language::English;
        Ok(Box::new(Preview { view, state:test_support::notification_demo_state(), destination, request:None, stage:0, frames:0, mention, clicked:false, started:Instant::now(), receiver:None, saved:capture_saved }))
    }))?;
    if !saved.load(Ordering::Relaxed) {
        std::process::exit(1);
    }
    Ok(())
}
