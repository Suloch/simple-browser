//! GL window/offscreen contexts, egui integration, and pane compositing
//! (spec §8.2).
//!
//! All Servo/GL plumbing lives here or in `browser.rs`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use egui_glow::EguiGlow;
use euclid::Point2D;
use euclid::default::Rect as UntypedRect;
use servo::{RenderingContext, WindowRenderingContext};
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::Window;

/// Blit callback returned by an offscreen rendering context.
pub type BlitCallback = Box<dyn Fn(&glow::Context, UntypedRect<i32>) + Send + Sync>;

pub struct Renderer {
    window_context: Rc<WindowRenderingContext>,
    egui: RefCell<EguiGlow>,
}

impl Renderer {
    pub fn new(event_loop: &ActiveEventLoop, window: &Window) -> Result<Self, String> {
        let display_handle = event_loop
            .display_handle()
            .map_err(|error| format!("no display handle: {error}"))?;
        let window_handle = window
            .window_handle()
            .map_err(|error| format!("no window handle: {error}"))?;

        let window_context = Rc::new(
            WindowRenderingContext::new(display_handle, window_handle, window.inner_size())
                .map_err(|error| format!("failed to create window rendering context: {error:?}"))?,
        );
        window_context
            .make_current()
            .map_err(|error| format!("make_current failed: {error:?}"))?;

        let egui = EguiGlow::new(event_loop, window_context.glow_gl_api(), None, None, false);

        Ok(Self {
            window_context,
            egui: RefCell::new(egui),
        })
    }

    pub fn window_context(&self) -> Rc<WindowRenderingContext> {
        self.window_context.clone()
    }

    pub fn make_current(&self) -> Result<(), String> {
        self.window_context
            .make_current()
            .map_err(|error| format!("make_current failed: {error:?}"))
    }

    pub fn resize(&self, size: winit::dpi::PhysicalSize<u32>) {
        self.window_context.resize(size);
    }

    pub fn on_window_event(&self, window: &Window, event: &winit::event::WindowEvent) {
        let _ = self.egui.borrow_mut().on_window_event(window, event);
    }

    /// Paint the UI built by `draw`, then present. Pane paints must happen
    /// before this call, while the GL context is current.
    pub fn paint_frame(&self, window: &Window, draw: impl FnMut(&mut egui::Ui)) {
        let mut egui = self.egui.borrow_mut();
        egui.run(window, draw);
        // egui may need another frame (new windows do a sizing pass, and
        // animations request repaints). Propagate that to winit; otherwise a
        // newly opened overlay only appears on the next input event.
        let needs_repaint = egui.egui_ctx.has_requested_repaint();
        // Blits target the window framebuffer, not the last offscreen one.
        self.window_context.prepare_for_rendering();
        egui.paint(window);
        self.window_context.present();
        if needs_repaint {
            window.request_redraw();
        }
    }
}

/// Add a paint callback that blits an offscreen pane context into `rect`.
pub fn add_blit(ui: &mut egui::Ui, rect: egui::Rect, render_to_parent: BlitCallback) {
    let callback = egui_glow::CallbackFn::new(move |info, painter| {
        let viewport = info.viewport_in_pixels();
        let target: UntypedRect<i32> = UntypedRect::new(
            Point2D::new(viewport.left_px, viewport.from_bottom_px),
            euclid::Size2D::new(viewport.width_px, viewport.height_px),
        );
        render_to_parent(painter.gl(), target);
    });
    ui.painter().add(egui::PaintCallback {
        rect,
        callback: Arc::new(callback),
    });
}
