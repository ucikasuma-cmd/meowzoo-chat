//! Mode "chat di atas game": jendela transparan tanpa bingkai, selalu di atas,
//! transparansi bisa diatur, bisa dikunci (klik tembus ke game), ukuran bisa diubah.
use crate::model::*;
use crate::{name_color, paint_platform_icon, text_tint, App, ACCENT};
use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, RichText, Stroke, TextFormat, ViewportCommand};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const HOTKEY_TEXT: &str = "Ctrl+Shift+L";

/// Tombol pintas global Ctrl+Shift+L untuk mengunci / membuka kunci,
/// tetap jalan walaupun yang sedang aktif adalah game.
pub fn start_hotkey(ctx: egui::Context) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    #[cfg(windows)]
    {
        let pressed = flag.clone();
        std::thread::spawn(move || {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn GetAsyncKeyState(vkey: i32) -> i16;
            }
            let down = |key: i32| -> bool { ((unsafe { GetAsyncKeyState(key) } as u16) & 0x8000) != 0 };
            let mut was_down = false;
            loop {
                // 0x11 = Ctrl, 0x10 = Shift, 0x4C = huruf L
                let now = down(0x11) && down(0x10) && down(0x4C);
                if now && !was_down {
                    pressed.store(true, Ordering::SeqCst);
                    ctx.request_repaint();
                }
                was_down = now;
                std::thread::sleep(Duration::from_millis(40));
            }
        });
    }
    #[cfg(not(windows))]
    let _ = ctx;
    flag
}

/// Sembunyikan jendela dari semua perekam layar (OBS Display Capture, screenshot, dll).
/// Butuh Windows 10 versi 2004 atau lebih baru. Return true kalau berhasil.
pub fn set_hidden_from_capture(hwnd: Option<isize>, hide: bool) -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SetWindowDisplayAffinity(hwnd: isize, affinity: u32) -> i32;
        }
        const WDA_NONE: u32 = 0x00;
        const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;
        if let Some(h) = hwnd {
            let mode = if hide { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
            return unsafe { SetWindowDisplayAffinity(h, mode) } != 0;
        }
        false
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, hide);
        false
    }
}

impl App {
    pub fn enter_float(&mut self, ctx: &egui::Context) {
        self.normal_size = ctx.input(|i| i.viewport().inner_rect.map(|r| r.size()));
        self.float_mode = true;
        self.locked = false;
        ctx.send_viewport_cmd(ViewportCommand::Decorations(false));
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(egui::vec2(self.cfg.float_size[0], self.cfg.float_size[1])));
        set_hidden_from_capture(self.hwnd, self.cfg.hide_from_capture);
    }

    fn exit_float(&mut self, ctx: &egui::Context) {
        if let Some(size) = ctx.input(|i| i.viewport().inner_rect.map(|r| r.size())) {
            self.cfg.float_size = [size.x, size.y];
        }
        self.float_mode = false;
        self.locked = false;
        set_hidden_from_capture(self.hwnd, false);
        ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(false));
        ctx.send_viewport_cmd(ViewportCommand::Decorations(true));
        let level = if self.cfg.always_on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(self.normal_size.unwrap_or(egui::vec2(460.0, 720.0))));
        self.cfg.save();
    }

    fn set_locked(&mut self, ctx: &egui::Context, locked: bool) {
        self.locked = locked;
        self.lock_time = Instant::now();
        ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(locked));
    }

    pub fn float_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.hotkey.swap(false, Ordering::SeqCst) {
            self.set_locked(&ctx, !self.locked);
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::TRANSPARENT).inner_margin(Margin::same(6)))
            .show(ui, |ui| {
                let full = ui.max_rect();

                if !self.locked {
                    // garis tepi tipis supaya kelihatan batas jendelanya
                    ui.painter().rect_stroke(
                        full.expand(5.0),
                        CornerRadius::same(8),
                        Stroke::new(1.0, Color32::from_white_alpha(90)),
                        egui::StrokeKind::Inside,
                    );
                    self.float_header(ui, &ctx);
                    ui.add_space(6.0);
                } else if self.lock_time.elapsed() < Duration::from_secs(4) {
                    hint(ui, &format!("🔒 Terkunci — tekan {HOTKEY_TEXT} untuk membuka"));
                    ui.add_space(4.0);
                    ctx.request_repaint_after(Duration::from_millis(500));
                }

                self.alert_banner(ui);
                let alpha = self.cfg.float_opacity;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        if self.msgs.is_empty() && !self.locked {
                            hint(ui, "Belum ada chat");
                        }
                        let start = self.msgs.len().saturating_sub(80);
                        for m in self.msgs.iter().skip(start) {
                            float_row(ui, m, alpha, self.logos[m.platform as usize].as_ref(), self.cfg.colorful_text);
                            ui.add_space(4.0);
                        }
                    });

                if !self.locked {
                    // pegangan untuk mengubah ukuran (pojok kanan bawah)
                    let grip = egui::Rect::from_min_size(full.right_bottom() - egui::vec2(18.0, 18.0), egui::vec2(18.0, 18.0));
                    let resp = ui
                        .interact(grip, ui.scope_id().with("float_resize"), egui::Sense::drag())
                        .on_hover_cursor(egui::CursorIcon::ResizeSouthEast);
                    ui.painter().text(grip.center(), egui::Align2::CENTER_CENTER, "◢", FontId::proportional(14.0), ACCENT);
                    if resp.drag_started() {
                        ctx.send_viewport_cmd(ViewportCommand::BeginResize(egui::ResizeDirection::SouthEast));
                    }
                }
            });
    }

    fn float_header(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(12, 14, 20, 225))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    // pegangan untuk menggeser jendela
                    let handle = ui
                        .add(egui::Label::new(RichText::new("⠿ Chat").color(Color32::WHITE)).sense(egui::Sense::drag()))
                        .on_hover_cursor(egui::CursorIcon::Grab)
                        .on_hover_text("Tahan dan geser untuk memindahkan");
                    if handle.drag_started() {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                    ui.add_space(6.0);
                    ui.spacing_mut().slider_width = 80.0;
                    ui.add(egui::Slider::new(&mut self.cfg.float_opacity, 0.0..=1.0).show_value(false))
                        .on_hover_text("Transparansi latar chat");
                    ui.label(RichText::new(format!("{:.0}%", self.cfg.float_opacity * 100.0)).color(Color32::WHITE).size(12.0));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("✕").on_hover_text("Kembali ke tampilan biasa").clicked() {
                            self.exit_float(ctx);
                        }
                        let hidden = self.cfg.hide_from_capture;
                        let eye = if hidden { RichText::new("🙈").color(ACCENT) } else { RichText::new("👁").color(Color32::WHITE) };
                        let tip = if hidden {
                            "Tersembunyi dari OBS: penonton TIDAK melihat jendela chat ini. Klik untuk menampilkan."
                        } else {
                            "Terlihat di OBS: jendela chat ini ikut terekam Display Capture. Klik untuk menyembunyikan."
                        };
                        if ui.button(eye).on_hover_text(tip).clicked() {
                            self.cfg.hide_from_capture = !hidden;
                            set_hidden_from_capture(self.hwnd, self.cfg.hide_from_capture);
                            self.cfg.save();
                        }
                        if ui
                            .button("🔒 Kunci")
                            .on_hover_text(format!("Klik tembus ke game. Buka lagi dengan {HOTKEY_TEXT}"))
                            .clicked()
                        {
                            self.cfg.save();
                            self.set_locked(ctx, true);
                        }
                    });
                });
            });
    }
}

fn hint(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(Color32::from_black_alpha(170))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(Color32::WHITE).size(12.0));
        });
}

fn float_row(ui: &mut egui::Ui, m: &ChatMsg, alpha: f32, logo: Option<&egui::TextureHandle>, colorful: bool) {
    let a = (alpha.clamp(0.0, 1.0) * 235.0) as u8;
    let fill = match m.kind {
        Kind::Donation => Color32::from_rgba_unmultiplied(70, 52, 10, a.max(60)),
        Kind::Member => Color32::from_rgba_unmultiplied(18, 60, 36, a.max(60)),
        Kind::Follow => Color32::from_rgba_unmultiplied(14, 48, 60, a.max(60)),
        Kind::Subscribe => Color32::from_rgba_unmultiplied(80, 20, 50, a.max(60)),
        Kind::Chat => Color32::from_rgba_unmultiplied(14, 16, 24, a),
    };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin { left: 8, right: 10, top: 5, bottom: 6 })
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 18.0), egui::Sense::hover());
                let icon = egui::Rect::from_center_size(rect.center(), egui::vec2(15.0, 15.0));
                paint_platform_icon(ui, icon, m.platform, logo);

                let mut job = egui::text::LayoutJob::default();
                let name_c = if m.owner { ACCENT } else { name_color(&m.name) };
                job.append(&m.name, 0.0, TextFormat::simple(FontId::proportional(15.0), name_c));
                job.append("  ", 0.0, TextFormat::default());
                if let (Some(amount), Platform::Youtube) = (&m.amount, m.platform) {
                    job.append(&format!("[{amount}] "), 0.0, TextFormat::simple(FontId::proportional(15.0), ACCENT));
                }
                let text_c = if m.bot {
                    Color32::from_rgb(0xb8, 0xb0, 0xd8)
                } else if colorful && m.kind == Kind::Chat {
                    text_tint(&m.name)
                } else {
                    Color32::WHITE
                };
                job.append(&m.text, 0.0, TextFormat::simple(FontId::proportional(15.0), text_c));
                job.wrap.max_width = ui.available_width();
                ui.add(egui::Label::new(job).wrap());
            });
        });
}
