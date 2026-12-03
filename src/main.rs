//! simple-browser — entry point (M1).

mod app;
mod browser;
mod commands;
mod config;
mod hints;
mod keymap;
mod layout;
mod render;
mod ui;

use std::error::Error;

use winit::event_loop::EventLoop;

use crate::app::App;
use crate::browser::{Waker, WakerEvent};

fn main() -> Result<(), Box<dyn Error>> {
    // Servo's networking uses rustls; install the provider before Servo starts.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    let initial = std::env::args().nth(1);
    let event_loop = EventLoop::<WakerEvent>::with_user_event().build()?;
    let waker = Waker::new(&event_loop);
    let mut app = App::new(waker, initial);
    event_loop.run_app(&mut app)?;
    Ok(())
}
