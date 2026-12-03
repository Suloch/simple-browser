//! Servo integration: WebView creation, delegates, input forwarding and
//! navigation (spec §7.7, §8.1, §8.3).
//!
//! No other module imports Servo types.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use euclid::{Point2D, Scale};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use servo::{
    CSSPixel, CreateNewWebViewRequest, DeviceIndependentPixel, DevicePixel, EventLoopWaker,
    InputEvent, JSValue, KeyboardEvent, LoadStatus, MouseButton as ServoMouseButton,
    MouseButtonAction, MouseButtonEvent, MouseMoveEvent, OffscreenRenderingContext, Servo,
    ServoBuilder, WebView, WebViewBuilder, WebViewDelegate, WebViewPoint, WheelDelta, WheelEvent,
    WheelMode, WindowRenderingContext,
};
use url::Url;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, KeyEvent as WinitKeyEvent, MouseScrollDelta};
use winit::event_loop::{EventLoop, EventLoopProxy};
use winit::keyboard::{
    Key as WinitKey, KeyLocation as WinitKeyLocation, ModifiersState, NamedKey as WinitNamedKey,
};

use crate::commands::NavTarget;
use crate::layout::PaneId;
use crate::render::BlitCallback;

/// Display label used instead of the `data:` URL for the bundled start page.
pub const START_LABEL: &str = "about:start";

const START_HTML: &str = include_str!("../resources/start.html");

/// True when the currently focused element accepts text input (spec §7.1).
const AUTO_INSERT_SCRIPT: &str = r#"
(() => {
  const element = document.activeElement;
  if (!element || element === document.body) return false;
  const tag = element.tagName;
  if (tag === 'TEXTAREA' || tag === 'SELECT') return true;
  if (element.isContentEditable) return true;
  if (tag === 'INPUT') {
    const type = (element.getAttribute('type') || 'text').toLowerCase();
    return ['text', 'search', 'email', 'url', 'tel', 'password', 'number',
            'date', 'datetime-local', 'month', 'week', 'time'].indexOf(type) !== -1;
  }
  return false;
})()
"#;

/// Focus the first visible editable element (`gi`); returns true on success.
const FOCUS_FIRST_EDITABLE_SCRIPT: &str = r#"
(() => {
  const selector = 'input:not([type=hidden]):not([disabled]), textarea:not([disabled]), select:not([disabled]), [contenteditable]:not([contenteditable="false"])';
  const elements = Array.prototype.slice.call(document.querySelectorAll(selector));
  for (const element of elements) {
    const rect = element.getBoundingClientRect();
    const style = getComputedStyle(element);
    if (rect.width > 0 && rect.height > 0 &&
        style.visibility !== 'hidden' && style.display !== 'none' &&
        rect.bottom > 0 && rect.top < innerHeight &&
        rect.right > 0 && rect.left < innerWidth) {
      element.focus();
      return true;
    }
  }
  return false;
})()
"#;

const HINTS_SCRIPT: &str = include_str!("../resources/hints.js");
const BLUR_SCRIPT: &str = "if (document.activeElement) document.activeElement.blur();";
const SCROLL_TOP_SCRIPT: &str = "window.scrollTo(0, 0);";
const SCROLL_BOTTOM_SCRIPT: &str =
    "window.scrollTo(0, document.documentElement.scrollHeight || document.body.scrollHeight);";

/// Bridges Servo's event-loop waker to winit's user events.
#[derive(Clone)]
pub struct Waker(EventLoopProxy<WakerEvent>);

#[derive(Debug)]
pub struct WakerEvent;

impl Waker {
    pub fn new(event_loop: &EventLoop<WakerEvent>) -> Self {
        Self(event_loop.create_proxy())
    }
}

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        if let Err(error) = self.0.send_event(WakerEvent) {
            log::warn!("failed to wake event loop: {error}");
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadState {
    Started,
    HeadParsed,
    Complete,
    Stopped,
}

impl LoadState {
    pub fn label(self) -> &'static str {
        match self {
            LoadState::Started => "LOAD",
            LoadState::HeadParsed => "LOAD",
            LoadState::Complete => "",
            LoadState::Stopped => "STOP",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserMouseButton {
    Primary,
    Secondary,
    Auxiliary,
    Back,
    Forward,
    Other(u16),
}

/// Opaque holder for Servo's new-WebView request. Apps pass it back to
/// [`Browser::create_pane_from_request`] without naming Servo types.
pub struct NewWindowRequest(CreateNewWebViewRequest);

pub enum BrowserEvent {
    Title {
        pane: PaneId,
        title: Option<String>,
    },
    Url {
        pane: PaneId,
        url: String,
    },
    Load {
        pane: PaneId,
        state: LoadState,
    },
    Frame,
    Closed {
        pane: PaneId,
    },
    /// Result of the post-click editable-element check.
    AutoInsert {
        pane: PaneId,
        editable: bool,
    },
    /// Result of `gi` (focus first visible editable element).
    FocusFirstEditable {
        pane: PaneId,
        focused: bool,
    },
    /// Result of a hint-collection request; `request` correlates the reply.
    Hints {
        pane: PaneId,
        request: u64,
        result: Result<String, String>,
    },
    /// A page requested a new WebView (`target=_blank`, `window.open`).
    NewWindow {
        request: NewWindowRequest,
    },
}

pub type EventSink = Rc<dyn Fn(BrowserEvent)>;

pub struct Browser {
    servo: Servo,
    window_context: Rc<WindowRenderingContext>,
    start_url: Url,
}

impl Browser {
    pub fn new(
        window_context: Rc<WindowRenderingContext>,
        waker: Box<dyn EventLoopWaker>,
    ) -> Result<Self, String> {
        let servo = ServoBuilder::default().event_loop_waker(waker).build();
        servo.setup_logging();

        let start_url = build_start_url()?;
        Ok(Self {
            servo,
            window_context,
            start_url,
        })
    }

    pub fn spin_event_loop(&self) {
        self.servo.spin_event_loop();
    }

    pub fn create_pane(
        &self,
        id: PaneId,
        target: &NavTarget,
        size: PhysicalSize<u32>,
        hidpi_scale: f32,
        sink: EventSink,
    ) -> Pane {
        let context = Rc::new(self.window_context.offscreen_context(size));
        let (url, display_url) = match target {
            NavTarget::StartPage => (self.start_url.clone(), START_LABEL.to_string()),
            NavTarget::Url(url) => (url.clone(), url.to_string()),
        };

        let delegate: Rc<dyn WebViewDelegate> = Rc::new(Delegate {
            pane: id,
            sink: sink.clone(),
            start_url: self.start_url.clone(),
        });

        let webview = WebViewBuilder::new(&self.servo, context.clone())
            .url(url)
            .hidpi_scale_factor(Scale::<f32, DeviceIndependentPixel, DevicePixel>::new(
                hidpi_scale,
            ))
            .delegate(delegate)
            .build();
        webview.set_focused(true);
        webview.resize(size);

        Pane {
            id,
            sink,
            webview,
            context,
            title: RefCell::new(None),
            display_url: RefCell::new(display_url),
            load: Cell::new(LoadState::Started),
        }
    }

    /// Build a pane from a page-initiated new-WebView request.
    pub fn create_pane_from_request(
        &self,
        id: PaneId,
        request: NewWindowRequest,
        size: PhysicalSize<u32>,
        hidpi_scale: f32,
        sink: EventSink,
    ) -> Pane {
        let context = Rc::new(self.window_context.offscreen_context(size));
        let delegate: Rc<dyn WebViewDelegate> = Rc::new(Delegate {
            pane: id,
            sink: sink.clone(),
            start_url: self.start_url.clone(),
        });

        let webview = request
            .0
            .builder(context.clone())
            .hidpi_scale_factor(Scale::<f32, DeviceIndependentPixel, DevicePixel>::new(
                hidpi_scale,
            ))
            .delegate(delegate)
            .build();
        webview.set_focused(true);
        webview.resize(size);
        let display_url = webview
            .url()
            .map(|url| {
                if url == self.start_url {
                    START_LABEL.to_string()
                } else {
                    url.to_string()
                }
            })
            .unwrap_or_else(|| "about:blank".to_string());

        Pane {
            id,
            sink,
            webview,
            context,
            title: RefCell::new(None),
            display_url: RefCell::new(display_url),
            load: Cell::new(LoadState::Started),
        }
    }

    pub fn load(&self, pane: &Pane, target: &NavTarget) {
        match target {
            NavTarget::StartPage => {
                pane.set_display_url(START_LABEL);
                pane.webview.load(self.start_url.clone());
            }
            NavTarget::Url(url) => {
                pane.set_display_url(url.as_str());
                pane.webview.load(url.clone());
            }
        }
    }
}

pub struct Pane {
    id: PaneId,
    sink: EventSink,
    webview: WebView,
    context: Rc<OffscreenRenderingContext>,
    title: RefCell<Option<String>>,
    display_url: RefCell<String>,
    load: Cell<LoadState>,
}

impl Pane {
    pub fn id(&self) -> PaneId {
        self.id
    }

    pub fn title(&self) -> Option<String> {
        self.title.borrow().clone()
    }

    pub fn display_url(&self) -> String {
        self.display_url.borrow().clone()
    }

    pub fn load_state(&self) -> LoadState {
        self.load.get()
    }

    pub(crate) fn set_title(&self, title: Option<String>) {
        *self.title.borrow_mut() = title;
    }

    pub(crate) fn set_display_url(&self, url: &str) {
        *self.display_url.borrow_mut() = url.to_string();
    }

    pub(crate) fn set_load_state(&self, state: LoadState) {
        self.load.set(state);
    }

    pub fn paint(&self) {
        self.webview.paint();
    }

    pub fn resize(&self, size: PhysicalSize<u32>) {
        // `WebView::resize` resizes its rendering context *and* updates the
        // page viewport (reflow + repaint). Do not resize the context directly
        // first: Servo's Painter returns early when the context already has the
        // requested size, which would leave the page at its old viewport.
        self.webview.resize(size);
    }

    pub fn show(&self) {
        self.webview.show();
    }

    pub fn hide(&self) {
        self.webview.hide();
    }

    pub fn set_focused(&self, focused: bool) {
        self.webview.set_focused(focused);
    }

    pub fn set_hidpi_scale_factor(&self, scale: f32) {
        self.webview.set_hidpi_scale_factor(
            Scale::<f32, DeviceIndependentPixel, DevicePixel>::new(scale),
        );
    }

    pub fn blit_callback(&self) -> Option<BlitCallback> {
        self.context.render_to_parent_callback()
    }

    pub fn notify_key(&self, event: &WinitKeyEvent, modifiers: ModifiersState) {
        let event = keyboard_event_from_winit(event, modifiers);
        self.webview.notify_input_event(InputEvent::Keyboard(event));
    }

    pub fn notify_mouse_move(&self, x: f32, y: f32) {
        self.webview
            .notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(page_point(x, y))));
    }

    pub fn notify_mouse_button(&self, down: bool, button: BrowserMouseButton, x: f32, y: f32) {
        let action = if down {
            MouseButtonAction::Down
        } else {
            MouseButtonAction::Up
        };
        let button = match button {
            BrowserMouseButton::Primary => ServoMouseButton::Primary,
            BrowserMouseButton::Secondary => ServoMouseButton::Secondary,
            BrowserMouseButton::Auxiliary => ServoMouseButton::Auxiliary,
            BrowserMouseButton::Back => ServoMouseButton::Back,
            BrowserMouseButton::Forward => ServoMouseButton::Forward,
            BrowserMouseButton::Other(value) => ServoMouseButton::Other(value),
        };
        self.webview
            .notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
                action,
                button,
                page_point(x, y),
            )));
    }

    pub fn notify_wheel(&self, x: f32, y: f32, delta_x: f64, delta_y: f64, line_delta: bool) {
        let mode = if line_delta {
            WheelMode::DeltaLine
        } else {
            WheelMode::DeltaPixel
        };
        self.webview
            .notify_input_event(InputEvent::Wheel(WheelEvent::new(
                WheelDelta {
                    x: delta_x,
                    y: delta_y,
                    z: 0.0,
                    mode,
                },
                page_point(x, y),
            )));
    }

    pub fn notify_wheel_from_winit(&self, x: f32, y: f32, delta: MouseScrollDelta) {
        let (delta_x, delta_y, line) = match delta {
            MouseScrollDelta::LineDelta(dx, dy) => ((dx as f64) * 76.0, (dy as f64) * 76.0, true),
            MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y, false),
        };
        self.notify_wheel(x, y, delta_x, delta_y, line);
    }

    /// Schedule the post-click editable-element check (auto-insert, §7.1).
    pub fn check_auto_insert(&self) {
        let sink = self.sink.clone();
        let pane = self.id;
        self.webview
            .evaluate_javascript(AUTO_INSERT_SCRIPT, move |result| {
                let editable = matches!(result, Ok(JSValue::Boolean(true)));
                (sink)(BrowserEvent::AutoInsert { pane, editable });
            });
    }

    /// `gi`: focus the first visible editable element.
    pub fn focus_first_editable(&self) {
        let sink = self.sink.clone();
        let pane = self.id;
        self.webview
            .evaluate_javascript(FOCUS_FIRST_EDITABLE_SCRIPT, move |result| {
                let focused = matches!(result, Ok(JSValue::Boolean(true)));
                (sink)(BrowserEvent::FocusFirstEditable { pane, focused });
            });
    }

    /// Collect hint candidates; the reply carries `request` for correlation.
    pub fn collect_hints(&self, request: u64) {
        let sink = self.sink.clone();
        let pane = self.id;
        self.webview
            .evaluate_javascript(HINTS_SCRIPT, move |result| {
                let result = match result {
                    Ok(JSValue::String(json)) => Ok(json),
                    Ok(other) => Err(format!("unexpected hint result: {other:?}")),
                    Err(error) => Err(format!("hint script failed: {error:?}")),
                };
                (sink)(BrowserEvent::Hints {
                    pane,
                    request,
                    result,
                });
            });
    }

    /// Activate hint `index`: focus editable elements, click everything else.
    pub fn activate_hint(&self, index: usize, editable: bool) {
        let action = if editable { "focus()" } else { "click()" };
        let script = format!(
            "(() => {{ const el = window.__sbHints && window.__sbHints[{index}]; \
             if (el) {{ el.{action}; }} window.__sbHints = null; }})()"
        );
        self.webview.evaluate_javascript(script, |_| {});
    }

    /// Ratio from CSS pixels to logical window pixels (accounts for hidpi and
    /// page zoom).
    pub fn css_to_logical_scale(&self) -> f32 {
        let device_per_css = self.webview.device_pixels_per_css_pixel().get();
        let device_per_logical = self.webview.hidpi_scale_factor().get();
        if device_per_logical > 0.0 {
            device_per_css / device_per_logical
        } else {
            1.0
        }
    }

    pub fn blur_active_element(&self) {
        self.webview.evaluate_javascript(BLUR_SCRIPT, |_| {});
    }

    pub fn scroll_to_top(&self) {
        self.webview.evaluate_javascript(SCROLL_TOP_SCRIPT, |_| {});
    }

    pub fn scroll_to_bottom(&self) {
        self.webview
            .evaluate_javascript(SCROLL_BOTTOM_SCRIPT, |_| {});
    }

    pub fn go_back(&self) {
        if self.webview.can_go_back() {
            let _ = self.webview.go_back(1);
        }
    }

    pub fn go_forward(&self) {
        if self.webview.can_go_forward() {
            let _ = self.webview.go_forward(1);
        }
    }

    pub fn reload(&self) {
        self.webview.reload();
    }
}

fn page_point(x: f32, y: f32) -> WebViewPoint {
    WebViewPoint::Page(Point2D::<f32, CSSPixel>::new(x, y))
}

struct Delegate {
    pane: PaneId,
    sink: EventSink,
    start_url: Url,
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, _webview: WebView) {
        (self.sink)(BrowserEvent::Frame);
    }

    fn notify_page_title_changed(&self, _webview: WebView, title: Option<String>) {
        (self.sink)(BrowserEvent::Title {
            pane: self.pane,
            title,
        });
    }

    fn notify_url_changed(&self, _webview: WebView, url: Url) {
        let display = if url == self.start_url {
            START_LABEL.to_string()
        } else {
            url.to_string()
        };
        (self.sink)(BrowserEvent::Url {
            pane: self.pane,
            url: display,
        });
    }

    fn notify_load_status_changed(&self, _webview: WebView, status: LoadStatus) {
        let state = match status {
            LoadStatus::Started => LoadState::Started,
            LoadStatus::HeadParsed => LoadState::HeadParsed,
            LoadStatus::Complete => LoadState::Complete,
            LoadStatus::Stopped => LoadState::Stopped,
        };
        (self.sink)(BrowserEvent::Load {
            pane: self.pane,
            state,
        });
    }

    fn notify_closed(&self, _webview: WebView) {
        (self.sink)(BrowserEvent::Closed { pane: self.pane });
    }

    fn request_create_new(&self, _parent_webview: WebView, request: CreateNewWebViewRequest) {
        (self.sink)(BrowserEvent::NewWindow {
            request: NewWindowRequest(request),
        });
    }
}

fn build_start_url() -> Result<Url, String> {
    let encoded = utf8_percent_encode(START_HTML, NON_ALPHANUMERIC).to_string();
    Url::parse(&format!("data:text/html;charset=utf-8,{encoded}"))
        .map_err(|error| format!("invalid start page data URL: {error}"))
}

// ---------------------------------------------------------------------------
// winit → keyboard-types conversion
// ---------------------------------------------------------------------------

fn keyboard_modifiers(modifiers: ModifiersState) -> keyboard_types::Modifiers {
    use keyboard_types::Modifiers;
    let mut result = Modifiers::empty();
    result.set(Modifiers::SHIFT, modifiers.shift_key());
    result.set(Modifiers::CONTROL, modifiers.control_key());
    result.set(Modifiers::ALT, modifiers.alt_key());
    result.set(Modifiers::META, modifiers.super_key());
    result
}

fn map_named_key(key: &WinitNamedKey) -> keyboard_types::NamedKey {
    use keyboard_types::NamedKey as Named;
    match key {
        WinitNamedKey::Enter => Named::Enter,
        WinitNamedKey::Escape => Named::Escape,
        WinitNamedKey::Tab => Named::Tab,
        WinitNamedKey::Backspace => Named::Backspace,
        WinitNamedKey::Delete => Named::Delete,
        WinitNamedKey::ArrowDown => Named::ArrowDown,
        WinitNamedKey::ArrowLeft => Named::ArrowLeft,
        WinitNamedKey::ArrowRight => Named::ArrowRight,
        WinitNamedKey::ArrowUp => Named::ArrowUp,
        WinitNamedKey::Home => Named::Home,
        WinitNamedKey::End => Named::End,
        WinitNamedKey::PageUp => Named::PageUp,
        WinitNamedKey::PageDown => Named::PageDown,
        WinitNamedKey::Shift => Named::Shift,
        WinitNamedKey::Control => Named::Control,
        WinitNamedKey::Alt => Named::Alt,
        WinitNamedKey::Meta => Named::Meta,
        WinitNamedKey::CapsLock => Named::CapsLock,
        _ => Named::Unidentified,
    }
}

fn keyboard_event_from_winit(
    key_event: &WinitKeyEvent,
    modifiers: ModifiersState,
) -> KeyboardEvent {
    use keyboard_types::{Code, Key, KeyState, Location};

    let key = match &key_event.logical_key {
        WinitKey::Character(character) => Key::Character(character.to_string()),
        // keyboard-types intentionally has no named Space; the DOM key is " ".
        WinitKey::Named(WinitNamedKey::Space) => Key::Character(" ".to_string()),
        WinitKey::Named(named) => Key::Named(map_named_key(named)),
        _ => Key::Named(keyboard_types::NamedKey::Unidentified),
    };
    let state = match key_event.state {
        ElementState::Pressed => KeyState::Down,
        ElementState::Released => KeyState::Up,
    };
    let location = match key_event.location {
        WinitKeyLocation::Standard => Location::Standard,
        WinitKeyLocation::Left => Location::Left,
        WinitKeyLocation::Right => Location::Right,
        WinitKeyLocation::Numpad => Location::Numpad,
    };

    KeyboardEvent::new(keyboard_types::KeyboardEvent {
        state,
        key,
        // Full physical-key mapping is deferred until the M2 key engine.
        code: Code::Unidentified,
        location,
        modifiers: keyboard_modifiers(modifiers),
        repeat: key_event.repeat,
        is_composing: false,
    })
}
