//! Application state, winit handler, and action dispatch (spec §6, §8.3).

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use egui::{Rect, pos2, vec2};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{
    ElementState, KeyEvent as WinitKeyEvent, MouseButton as WinitMouseButton, MouseScrollDelta,
    WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey as WinitNamedKey};
use winit::window::Window;

use url::Url;

use crate::browser::{
    Browser, BrowserEvent, BrowserMouseButton, EventSink, LoadState, NewWindowRequest, Pane, Waker,
    WakerEvent,
};
use crate::commands::{self, Action, NavTarget, PromptPrefill, SplitAxis};
use crate::config::Config;
use crate::hints::{self, HintKind};
use crate::keymap::{self, CommandLine, HandleOptions, InputState, Key, Mode, Outcome};
use crate::layout::{self, Axis, Direction, FloatingPane, Layer, NormRect, PaneId, Tab, TabId};
use crate::render::{self, BlitCallback, Renderer};
use crate::ui::{self, Chrome, HintLabel, HintOverlay};

const MESSAGE_DURATION: Duration = Duration::from_secs(2);
const SEQUENCE_TIMEOUT: Duration = Duration::from_secs(1);
const PREFIX_TIMEOUT: Duration = Duration::from_secs(2);

pub struct AppState {
    config: Config,
    window: Window,
    renderer: Renderer,
    browser: Browser,
    sink: OnceCell<EventSink>,

    tabs: RefCell<Vec<Tab>>,
    active_tab: Cell<usize>,
    panes: RefCell<HashMap<PaneId, PaneEntry>>,
    next_pane_id: Cell<PaneId>,
    next_tab_id: Cell<TabId>,

    keys: RefCell<InputState>,
    /// Active hint overlay, if any.
    hints: RefCell<Option<HintState>>,
    hint_request_id: Cell<u64>,
    /// The pane/request id/target of an in-flight hint collection.
    pending_hints: Cell<Option<(PaneId, u64, HintTarget)>>,
    /// Keys whose key-down was forwarded to the page; only these get key-ups.
    forwarded_keys: RefCell<HashSet<Key>>,
    sequence_deadline: Cell<Option<Instant>>,
    prefix_deadline: Cell<Option<Instant>>,
    message: RefCell<Option<(String, Instant)>>,

    initial: Option<Result<NavTarget, String>>,

    cursor: Cell<Option<PhysicalPosition<f64>>>,
    modifiers: Cell<ModifiersState>,
    quit: Cell<bool>,

    floating_visible: Cell<bool>,
    global_floating: RefCell<Vec<FloatingPane>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HintTarget {
    Follow,
    NewTabFocused,
    NewTabBackground,
    Split(SplitAxis),
    FloatTab,
    FloatGlobal,
}

struct HintState {
    pane: PaneId,
    hint_set: hints::HintSet,
    target: HintTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaneLocation {
    Tiled(usize),
    TabFloat(usize, usize),
    GlobalFloat(usize),
}

struct PaneEntry {
    pane: Pane,
    /// Size currently applied to the WebView's rendering context.
    size: Cell<PhysicalSize<u32>>,
    /// Size requested by the latest layout (applied once per frame in `draw`).
    target_size: Cell<PhysicalSize<u32>>,
}

impl PaneEntry {
    fn new(pane: Pane, size: PhysicalSize<u32>) -> Self {
        Self {
            pane,
            size: Cell::new(size),
            target_size: Cell::new(size),
        }
    }
}

impl AppState {
    fn new(
        config: Config,
        window: Window,
        renderer: Renderer,
        browser: Browser,
        initial: Option<Result<NavTarget, String>>,
    ) -> Self {
        Self {
            config,
            window,
            renderer,
            browser,
            sink: OnceCell::new(),
            tabs: RefCell::new(Vec::new()),
            active_tab: Cell::new(0),
            panes: RefCell::new(HashMap::new()),
            next_pane_id: Cell::new(1),
            next_tab_id: Cell::new(1),
            keys: RefCell::new(InputState::default()),
            hints: RefCell::new(None),
            hint_request_id: Cell::new(0),
            pending_hints: Cell::new(None),
            forwarded_keys: RefCell::new(HashSet::new()),
            sequence_deadline: Cell::new(None),
            prefix_deadline: Cell::new(None),
            message: RefCell::new(None),
            initial,
            cursor: Cell::new(None),
            modifiers: Cell::new(ModifiersState::empty()),
            quit: Cell::new(false),
            floating_visible: Cell::new(true),
            global_floating: RefCell::new(Vec::new()),
        }
    }

    fn startup(&self) {
        let target = match &self.initial {
            None => NavTarget::StartPage,
            Some(Ok(target)) => target.clone(),
            Some(Err(message)) => {
                self.set_message(message.clone());
                NavTarget::StartPage
            }
        };
        self.create_tab(target);
    }

    // ---------------------------------------------------------------------
    // Geometry / tabs
    // ---------------------------------------------------------------------

    fn scale_factor(&self) -> f64 {
        self.window.scale_factor()
    }

    fn content_rect(&self) -> Rect {
        let logical = self
            .window
            .inner_size()
            .to_logical::<f32>(self.scale_factor());
        Rect::from_min_size(
            pos2(0.0, ui::STATUS_HEIGHT),
            vec2(
                logical.width.max(1.0),
                (logical.height - ui::STATUS_HEIGHT).max(1.0),
            ),
        )
    }

    fn focused_pane_id(&self) -> Option<PaneId> {
        self.tabs
            .borrow()
            .get(self.active_tab.get())
            .map(|tab| tab.focused)
    }

    fn focused_url(&self) -> Option<String> {
        let pane_id = self.focused_pane_id()?;
        self.panes
            .borrow()
            .get(&pane_id)
            .map(|entry| entry.pane.display_url())
    }

    fn pane_location(&self, pane_id: PaneId) -> Option<PaneLocation> {
        {
            let tabs = self.tabs.borrow();
            for (index, tab) in tabs.iter().enumerate() {
                if layout::contains_pane(tab.tiled.as_ref(), pane_id) {
                    return Some(PaneLocation::Tiled(index));
                }
                if let Some(findex) = tab.floating.iter().position(|f| f.pane == pane_id) {
                    return Some(PaneLocation::TabFloat(index, findex));
                }
            }
        }
        self.global_floating
            .borrow()
            .iter()
            .position(|f| f.pane == pane_id)
            .map(PaneLocation::GlobalFloat)
    }

    /// Raise a floating pane to the top of its own list.
    fn raise_float(&self, pane_id: PaneId) {
        match self.pane_location(pane_id) {
            Some(PaneLocation::TabFloat(tab_index, index)) => {
                let mut tabs = self.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(tab_index)
                    && index < tab.floating.len()
                    && index + 1 != tab.floating.len()
                {
                    let floating = tab.floating.remove(index);
                    tab.floating.push(floating);
                }
            }
            Some(PaneLocation::GlobalFloat(index)) => {
                let mut global = self.global_floating.borrow_mut();
                if index + 1 != global.len() {
                    let floating = global.remove(index);
                    global.push(floating);
                }
            }
            _ => {}
        }
    }

    fn set_focus(&self, pane_id: PaneId) {
        let active = self.active_tab.get();
        if let Some(tab) = self.tabs.borrow_mut().get_mut(active) {
            tab.focused = pane_id;
            tab.focus_mru.retain(|id| *id != pane_id);
            tab.focus_mru.insert(0, pane_id);
        }
        self.raise_float(pane_id);
    }

    fn create_tab(&self, target: NavTarget) {
        self.create_tab_with_activation(target, true);
    }

    /// Create a tab without switching to it (`;T`).
    fn create_tab_inactive(&self, target: NavTarget) {
        self.create_tab_with_activation(target, false);
    }

    fn create_tab_with_activation(&self, target: NavTarget, activate: bool) {
        let content = self.content_rect();
        let size = layout::physical_size(content, self.scale_factor());
        let _ = self.renderer.make_current();

        let pane_id = self.next_pane_id.get();
        self.next_pane_id.set(pane_id + 1);
        let sink = self
            .sink
            .get()
            .expect("event sink must be installed before creating panes")
            .clone();
        let pane =
            self.browser
                .create_pane(pane_id, &target, size, self.scale_factor() as f32, sink);

        self.add_tab(pane, size, activate);
    }

    /// Create an active tab from a page-initiated new-WebView request.
    fn create_tab_from_request(&self, request: NewWindowRequest) {
        let content = self.content_rect();
        let size = layout::physical_size(content, self.scale_factor());
        let _ = self.renderer.make_current();

        let pane_id = self.next_pane_id.get();
        self.next_pane_id.set(pane_id + 1);
        let sink = self
            .sink
            .get()
            .expect("event sink must be installed before creating panes")
            .clone();
        let pane = self.browser.create_pane_from_request(
            pane_id,
            request,
            size,
            self.scale_factor() as f32,
            sink,
        );

        self.add_tab(pane, size, true);
    }

    fn add_tab(&self, pane: Pane, initial_size: PhysicalSize<u32>, activate: bool) {
        let pane_id = pane.id();
        let tab_id = self.next_tab_id.get();
        self.next_tab_id.set(tab_id + 1);

        self.panes
            .borrow_mut()
            .insert(pane_id, PaneEntry::new(pane, initial_size));
        let index = self.tabs.borrow().len();
        self.tabs.borrow_mut().push(Tab::single(tab_id, pane_id));
        if activate {
            self.active_tab.set(index);
            self.reset_input();
        }
        self.relayout();
    }

    fn create_floating(&self, target: NavTarget, global: bool) {
        if !global && self.tabs.borrow().get(self.active_tab.get()).is_none() {
            return;
        }
        let content = self.content_rect();
        let norm = layout::centered_norm_rect(content, self.config.min_pane_size);
        let rect = layout::norm_rect_to_rect(norm, content);
        let size = layout::physical_size(rect, self.scale_factor());
        let _ = self.renderer.make_current();

        let pane_id = self.next_pane_id.get();
        self.next_pane_id.set(pane_id + 1);
        let sink = self
            .sink
            .get()
            .expect("event sink must be installed before creating panes")
            .clone();
        let pane =
            self.browser
                .create_pane(pane_id, &target, size, self.scale_factor() as f32, sink);
        self.panes
            .borrow_mut()
            .insert(pane_id, PaneEntry::new(pane, size));

        let floating = FloatingPane {
            pane: pane_id,
            rect: norm,
        };
        if global {
            self.global_floating.borrow_mut().push(floating);
        } else {
            let active = self.active_tab.get();
            if let Some(tab) = self.tabs.borrow_mut().get_mut(active) {
                tab.floating.push(floating);
            }
        }

        self.floating_visible.set(true);
        self.set_focus(pane_id);
        self.reset_input();
        self.relayout();
    }

    fn toggle_float(&self) {
        let Some(pane_id) = self.focused_pane_id() else {
            return;
        };
        match self.pane_location(pane_id) {
            Some(PaneLocation::Tiled(_)) => {
                let active = self.active_tab.get();
                let content = self.content_rect();
                let norm = layout::centered_norm_rect(content, self.config.min_pane_size);
                {
                    let mut tabs = self.tabs.borrow_mut();
                    let Some(tab) = tabs.get_mut(active) else {
                        return;
                    };
                    if !layout::remove_pane(&mut tab.tiled, pane_id) {
                        return;
                    }
                    tab.zoomed = None;
                    tab.floating.push(FloatingPane {
                        pane: pane_id,
                        rect: norm,
                    });
                    tab.focused = pane_id;
                    tab.focus_mru.retain(|id| *id != pane_id);
                    tab.focus_mru.insert(0, pane_id);
                }
                self.floating_visible.set(true);
                self.reset_input();
                self.relayout();
            }
            Some(PaneLocation::TabFloat(tab_index, index)) => {
                {
                    let mut tabs = self.tabs.borrow_mut();
                    let Some(tab) = tabs.get_mut(tab_index) else {
                        return;
                    };
                    if index >= tab.floating.len() {
                        return;
                    }
                    tab.floating.remove(index);
                }
                self.attach_float_to_tiled(pane_id);
            }
            Some(PaneLocation::GlobalFloat(index)) => {
                {
                    let mut global = self.global_floating.borrow_mut();
                    if index >= global.len() {
                        return;
                    }
                    global.remove(index);
                }
                let owner = self.active_tab.get();
                self.repair_other_tabs_after_global_move(pane_id, owner);
                self.attach_float_to_tiled(pane_id);
            }
            None => {}
        }
    }

    /// Insert a (now non-floating) pane into the active tab's tiled tree,
    /// splitting the MRU tiled pane side by side, or becoming the root.
    fn attach_float_to_tiled(&self, pane_id: PaneId) {
        let active = self.active_tab.get();
        {
            let mut tabs = self.tabs.borrow_mut();
            let Some(tab) = tabs.get_mut(active) else {
                return;
            };
            tab.zoomed = None;
            match tab.tiled.as_mut() {
                None => {
                    tab.tiled = Some(layout::Node::Leaf(pane_id));
                }
                Some(_) => {
                    let mru = tab
                        .focus_mru
                        .iter()
                        .copied()
                        .find(|id| layout::contains_pane(tab.tiled.as_ref(), *id))
                        .or_else(|| layout::tiled_pane_ids(tab.tiled.as_ref()).first().copied());
                    match mru {
                        Some(mru) => {
                            layout::split_leaf(&mut tab.tiled, mru, Axis::Horizontal, pane_id);
                        }
                        None => {
                            tab.tiled = Some(layout::Node::Leaf(pane_id));
                        }
                    }
                }
            }
            tab.focused = pane_id;
            tab.focus_mru.retain(|id| *id != pane_id);
            tab.focus_mru.insert(0, pane_id);
        }
        self.reset_input();
        self.relayout();
    }

    fn toggle_float_scope(&self) {
        let Some(pane_id) = self.focused_pane_id() else {
            return;
        };
        match self.pane_location(pane_id) {
            Some(PaneLocation::TabFloat(tab_index, index)) => {
                let floating = {
                    let mut tabs = self.tabs.borrow_mut();
                    let Some(tab) = tabs.get_mut(tab_index) else {
                        return;
                    };
                    if index >= tab.floating.len() {
                        return;
                    }
                    tab.floating.remove(index)
                };
                self.global_floating.borrow_mut().push(floating);
                self.set_focus(pane_id);

                // Moving the last tab pane to the global layer empties the tab.
                let empty = {
                    let tabs = self.tabs.borrow();
                    tabs.get(tab_index)
                        .is_some_and(|tab| tab.tiled.is_none() && tab.floating.is_empty())
                };
                if empty {
                    self.remove_tab_at(tab_index);
                    self.reset_input();
                }
                self.relayout();
            }
            Some(PaneLocation::GlobalFloat(index)) => {
                let floating = {
                    let mut global = self.global_floating.borrow_mut();
                    if index >= global.len() {
                        return;
                    }
                    global.remove(index)
                };
                let owner = self.active_tab.get();
                self.repair_other_tabs_after_global_move(pane_id, owner);
                let active = self.active_tab.get();
                if let Some(tab) = self.tabs.borrow_mut().get_mut(active) {
                    tab.floating.push(floating);
                }
                self.set_focus(pane_id);
                self.floating_visible.set(true);
                self.relayout();
            }
            _ => self.set_message("G: focused pane is not floating"),
        }
    }

    fn toggle_floating_visible(&self) {
        let visible = !self.floating_visible.get();
        self.floating_visible.set(visible);

        if !visible {
            let focused_is_float = self
                .focused_pane_id()
                .and_then(|pane| self.pane_location(pane))
                .is_some_and(|location| !matches!(location, PaneLocation::Tiled(_)));
            if focused_is_float {
                let active = self.active_tab.get();
                let tiled = {
                    let tabs = self.tabs.borrow();
                    tabs.get(active).and_then(|tab| {
                        let panes = layout::tiled_pane_ids(tab.tiled.as_ref());
                        tab.focus_mru
                            .iter()
                            .copied()
                            .find(|pane| panes.contains(pane))
                            .or_else(|| panes.first().copied())
                    })
                };
                if let Some(tiled) = tiled {
                    self.set_focus(tiled);
                    self.reset_input();
                }
            }
        }

        self.relayout();
    }

    fn enter_move_mode(&self) {
        let is_floating = self
            .focused_pane_id()
            .and_then(|pane| self.pane_location(pane))
            .is_some_and(|location| !matches!(location, PaneLocation::Tiled(_)));
        if !is_floating {
            self.set_message("m: focused pane is not floating");
            return;
        }
        let mut keys = self.keys.borrow_mut();
        keys.mode = Mode::Move;
        keys.pending.clear();
        keys.command = None;
        drop(keys);
        self.sequence_deadline.set(None);
        self.prefix_deadline.set(None);
        self.window.request_redraw();
    }

    fn move_floating(&self, direction: Direction, fine: bool) {
        let Some(pane_id) = self.focused_pane_id() else {
            return;
        };
        let step = if fine { 0.01 } else { 0.05 };
        match self.pane_location(pane_id) {
            Some(PaneLocation::TabFloat(tab_index, index)) => {
                let mut tabs = self.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(tab_index)
                    && let Some(floating) = tab.floating.get_mut(index)
                {
                    move_norm(&mut floating.rect, direction, step);
                }
            }
            Some(PaneLocation::GlobalFloat(index)) => {
                let mut global = self.global_floating.borrow_mut();
                if let Some(floating) = global.get_mut(index) {
                    move_norm(&mut floating.rect, direction, step);
                }
            }
            _ => return,
        }
        self.relayout();
    }

    /// After a global float moves into `owner_tab`, drop it from every other
    /// tab's focus list and repair their focus. Tabs left without their own
    /// panes are removed.
    fn repair_other_tabs_after_global_move(&self, pane_id: PaneId, owner_tab: usize) {
        let mut remove_tabs: Vec<usize> = Vec::new();
        {
            let mut tabs = self.tabs.borrow_mut();
            let global = self.global_floating.borrow();
            let visible = self.floating_visible.get();
            for (index, tab) in tabs.iter_mut().enumerate() {
                if index == owner_tab {
                    continue;
                }
                tab.focus_mru.retain(|id| *id != pane_id);
                if tab.tiled.is_none() && tab.floating.is_empty() {
                    remove_tabs.push(index);
                    continue;
                }
                if tab.focused == pane_id {
                    let mut candidates = tab_candidates(tab, &global, visible);
                    if candidates.is_empty() {
                        candidates = tab_candidates(tab, &global, true);
                    }
                    if let Some(next) = fallback_focus(tab, &candidates) {
                        tab.focused = next;
                    }
                }
            }
        }
        remove_tabs.sort_unstable();
        remove_tabs.dedup();
        for index in remove_tabs.into_iter().rev() {
            self.remove_tab_at(index);
        }
    }

    /// Remove a tab and all of its own panes (tiled + tab floats).
    fn remove_tab_at(&self, index: usize) {
        let tab = {
            let mut tabs = self.tabs.borrow_mut();
            if index >= tabs.len() {
                return;
            }
            tabs.remove(index)
        };
        let mut panes = layout::tiled_pane_ids(tab.tiled.as_ref());
        panes.extend(tab.floating.iter().map(|floating| floating.pane));
        for pane in panes {
            self.panes.borrow_mut().remove(&pane);
        }

        let remaining = self.tabs.borrow().len();
        if remaining == 0 {
            self.quit.set(true);
            return;
        }
        let mut active = self.active_tab.get();
        if index < active {
            active -= 1;
        }
        self.active_tab.set(active.min(remaining - 1));
    }

    fn split_focused(&self, target: NavTarget, requested: SplitAxis) -> Result<(), ()> {
        let active = self.active_tab.get();
        let content = self.content_rect();

        let (split_target, focused_rect) = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(tab) = tabs.get_mut(active) else {
                return Err(());
            };
            // Splitting a zoomed pane unzooms first (spec §7.6).
            tab.zoomed = None;

            let tiled = layout::tiled_pane_ids(tab.tiled.as_ref());
            let target = if tiled.contains(&tab.focused) {
                Some(tab.focused)
            } else if requested == SplitAxis::Auto {
                // A floating pane splits the MRU tiled pane instead.
                tab.focus_mru
                    .iter()
                    .copied()
                    .find(|pane| tiled.contains(pane))
                    .or_else(|| tiled.first().copied())
            } else {
                None
            };
            let Some(target) = target else {
                return Err(());
            };

            let layout = self.layout_for(tab, content);
            let Some((_, rect, _)) = layout.iter().find(|(pane, _, _)| *pane == target) else {
                return Err(());
            };
            (target, *rect)
        };

        let min = self.config.min_pane_size;
        let axis = match requested {
            SplitAxis::Horizontal => {
                if !layout::can_split(focused_rect, Axis::Horizontal, min) {
                    return Err(());
                }
                Axis::Horizontal
            }
            SplitAxis::Vertical => {
                if !layout::can_split(focused_rect, Axis::Vertical, min) {
                    return Err(());
                }
                Axis::Vertical
            }
            SplitAxis::Auto => {
                let preferred = if focused_rect.width() >= focused_rect.height() {
                    Axis::Horizontal
                } else {
                    Axis::Vertical
                };
                let other = if preferred == Axis::Horizontal {
                    Axis::Vertical
                } else {
                    Axis::Horizontal
                };
                if layout::can_split(focused_rect, preferred, min) {
                    preferred
                } else if layout::can_split(focused_rect, other, min) {
                    other
                } else {
                    return Err(());
                }
            }
        };

        let (_, new_rect) = layout::split_child_rects(focused_rect, axis, 0.5);
        let size = layout::physical_size(new_rect, self.scale_factor());
        let _ = self.renderer.make_current();

        let pane_id = self.next_pane_id.get();
        self.next_pane_id.set(pane_id + 1);
        let sink = self
            .sink
            .get()
            .expect("event sink must be installed before creating panes")
            .clone();
        let pane =
            self.browser
                .create_pane(pane_id, &target, size, self.scale_factor() as f32, sink);
        self.panes
            .borrow_mut()
            .insert(pane_id, PaneEntry::new(pane, size));

        let split_ok = {
            let mut tabs = self.tabs.borrow_mut();
            let tab = &mut tabs[active];
            let ok = layout::split_leaf(&mut tab.tiled, split_target, axis, pane_id);
            if ok {
                tab.focused = pane_id;
                tab.focus_mru.retain(|id| *id != pane_id);
                tab.focus_mru.insert(0, pane_id);
            }
            ok
        };
        if !split_ok {
            self.panes.borrow_mut().remove(&pane_id);
            return Err(());
        }

        self.reset_input();
        self.relayout();
        Ok(())
    }

    fn focus_directional(&self, direction: Direction) {
        let active = self.active_tab.get();
        let content = self.content_rect();
        let next = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(tab) = tabs.get_mut(active) else {
                return;
            };
            tab.zoomed = None;
            let layout = self.layout_for(tab, content);
            layout::directional_focus(&layout, tab.focused, direction, &tab.focus_mru)
        };
        if let Some(next) = next {
            self.set_focus(next);
            self.reset_input();
        }
        self.relayout();
    }

    fn focus_next_pane(&self) {
        let active = self.active_tab.get();
        let content = self.content_rect();
        let next = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(tab) = tabs.get_mut(active) else {
                return;
            };
            tab.zoomed = None;
            let layout = self.layout_for(tab, content);
            let panes: Vec<PaneId> = layout.iter().map(|(pane, _, _)| *pane).collect();
            if panes.len() <= 1 {
                None
            } else {
                let position = panes
                    .iter()
                    .position(|pane| *pane == tab.focused)
                    .unwrap_or(0);
                Some(panes[(position + 1) % panes.len()])
            }
        };
        if let Some(next) = next {
            self.set_focus(next);
            self.reset_input();
        }
        self.relayout();
    }

    fn toggle_zoom(&self) {
        let active = self.active_tab.get();
        {
            let mut tabs = self.tabs.borrow_mut();
            let Some(tab) = tabs.get_mut(active) else {
                return;
            };
            if !layout::contains_pane(tab.tiled.as_ref(), tab.focused) {
                return;
            }
            tab.zoomed = if tab.zoomed == Some(tab.focused) {
                None
            } else {
                Some(tab.focused)
            };
        }
        self.relayout();
    }

    fn resize_focused(&self, direction: Direction, fine: bool) {
        let Some(pane_id) = self.focused_pane_id() else {
            return;
        };
        let active = self.active_tab.get();
        let content = self.content_rect();
        let step = if fine { 0.01 } else { 0.05 };
        let min = self.config.min_pane_size;

        match self.pane_location(pane_id) {
            Some(PaneLocation::TabFloat(tab_index, index)) => {
                let mut tabs = self.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(tab_index) {
                    tab.zoomed = None;
                    if let Some(floating) = tab.floating.get_mut(index) {
                        resize_norm(&mut floating.rect, direction, step, content, min);
                    }
                }
            }
            Some(PaneLocation::GlobalFloat(index)) => {
                if let Some(tab) = self.tabs.borrow_mut().get_mut(active) {
                    tab.zoomed = None;
                }
                let mut global = self.global_floating.borrow_mut();
                if let Some(floating) = global.get_mut(index) {
                    resize_norm(&mut floating.rect, direction, step, content, min);
                }
            }
            _ => {
                let mut tabs = self.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(active) {
                    tab.zoomed = None;
                    if let Some(node) = tab.tiled.as_mut() {
                        layout::resize_focused(node, content, tab.focused, direction, step, min);
                    }
                }
            }
        }
        self.relayout();
    }

    fn relayout(&self) {
        // Pane resizes and focus/tab changes cancel hint mode (spec §7.4).
        self.cancel_hints();
        let content = self.content_rect();
        let scale = self.scale_factor();
        let active = self.active_tab.get();

        let (layout_panes, focused) = {
            let tabs = self.tabs.borrow();
            match tabs.get(active) {
                Some(tab) => (self.layout_for(tab, content), Some(tab.focused)),
                None => (Vec::new(), None),
            }
        };
        let visible: HashSet<PaneId> = layout_panes.iter().map(|(pane, _, _)| *pane).collect();

        {
            let panes = self.panes.borrow();
            for (pane_id, entry) in panes.iter() {
                if visible.contains(pane_id) {
                    entry.pane.show();
                } else {
                    entry.pane.hide();
                }
                entry.pane.set_focused(focused == Some(*pane_id));
            }

            // Defer actual WebView resizes to draw() so a burst of layout
            // changes in one frame results in at most one resize per pane.
            for (pane_id, rect, _layer) in &layout_panes {
                if let Some(entry) = panes.get(pane_id) {
                    entry.target_size.set(layout::physical_size(*rect, scale));
                }
            }
        }

        self.window.request_redraw();
    }

    fn close_pane(&self, pane_id: PaneId) {
        let Some(location) = self.pane_location(pane_id) else {
            return;
        };

        let mut affected_tabs: Vec<usize> = Vec::new();
        match location {
            PaneLocation::Tiled(tab_index) => {
                let mut tabs = self.tabs.borrow_mut();
                let tab = &mut tabs[tab_index];
                if !layout::remove_pane(&mut tab.tiled, pane_id) {
                    return;
                }
                tab.focus_mru.retain(|id| *id != pane_id);
                if tab.zoomed == Some(pane_id) {
                    tab.zoomed = None;
                }
                affected_tabs.push(tab_index);
            }
            PaneLocation::TabFloat(tab_index, index) => {
                let mut tabs = self.tabs.borrow_mut();
                let tab = &mut tabs[tab_index];
                if index >= tab.floating.len() {
                    return;
                }
                tab.floating.remove(index);
                tab.focus_mru.retain(|id| *id != pane_id);
                affected_tabs.push(tab_index);
            }
            PaneLocation::GlobalFloat(index) => {
                {
                    let mut global = self.global_floating.borrow_mut();
                    if index >= global.len() {
                        return;
                    }
                    global.remove(index);
                }
                let mut tabs = self.tabs.borrow_mut();
                for tab in tabs.iter_mut() {
                    tab.focus_mru.retain(|id| *id != pane_id);
                }
                affected_tabs.extend(0..tabs.len());
            }
        }

        self.panes.borrow_mut().remove(&pane_id);

        // Repair focus in every affected tab; tabs with no tiled and no tab
        // floating panes are removed (spec §6 invariants).
        let mut remove_tabs: Vec<usize> = Vec::new();
        {
            let mut tabs = self.tabs.borrow_mut();
            let global = self.global_floating.borrow();
            let visible = self.floating_visible.get();
            affected_tabs.sort_unstable();
            affected_tabs.dedup();
            for index in affected_tabs {
                let Some(tab) = tabs.get(index) else {
                    continue;
                };
                if tab.tiled.is_none() && tab.floating.is_empty() {
                    remove_tabs.push(index);
                    continue;
                }

                let mut candidates = tab_candidates(tab, &global, visible);
                if candidates.is_empty() {
                    // Hidden floating panes still need a valid focus target.
                    candidates = tab_candidates(tab, &global, true);
                }
                if !candidates.contains(&tab.focused)
                    && let Some(next) = fallback_focus(tab, &candidates)
                {
                    tabs[index].focused = next;
                }
            }
        }

        remove_tabs.sort_unstable();
        remove_tabs.dedup();
        for index in remove_tabs.into_iter().rev() {
            self.remove_tab_at(index);
        }

        self.reset_input();
        if self.quit.get() {
            return;
        }
        self.relayout();
    }

    fn set_active_tab(&self, index: usize) {
        if index >= self.tabs.borrow().len() {
            return;
        }
        self.active_tab.set(index);
        self.ensure_active_focus();
        self.reset_input();
        self.relayout();
    }

    /// Repair the active tab's focus if its pane is no longer focusable
    /// (e.g. a global float was closed from another tab).
    fn ensure_active_focus(&self) {
        let active = self.active_tab.get();
        let global = self.global_floating.borrow();
        let visible = self.floating_visible.get();
        let mut tabs = self.tabs.borrow_mut();
        let Some(tab) = tabs.get(active) else {
            return;
        };
        let mut candidates = tab_candidates(tab, &global, visible);
        if candidates.is_empty() {
            candidates = tab_candidates(tab, &global, true);
        }
        if !candidates.contains(&tab.focused)
            && let Some(next) = fallback_focus(tab, &candidates)
        {
            tabs[active].focused = next;
        }
    }

    fn switch_tab(&self, offset: isize) {
        let len = self.tabs.borrow().len();
        if len == 0 {
            return;
        }
        let next = ((self.active_tab.get() as isize + offset).rem_euclid(len as isize)) as usize;
        self.set_active_tab(next);
    }

    /// Close the active tab and all its panes; closing the last tab exits.
    fn close_active_tab(&self) {
        let index = self.active_tab.get();
        self.remove_tab_at(index);
        self.reset_input();
        if !self.quit.get() {
            self.relayout();
        }
    }

    // ---------------------------------------------------------------------
    // Browser events
    // ---------------------------------------------------------------------

    fn on_browser_event(&self, event: BrowserEvent) {
        match event {
            BrowserEvent::Title { pane, title } => {
                if let Some(entry) = self.panes.borrow().get(&pane) {
                    entry.pane.set_title(title);
                }
            }
            BrowserEvent::Url { pane, url } => {
                if self.hint_target_pane() == Some(pane) {
                    self.cancel_hints();
                }
                if let Some(entry) = self.panes.borrow().get(&pane) {
                    entry.pane.set_display_url(&url);
                }
            }
            BrowserEvent::Load { pane, state } => {
                if state == LoadState::Started && self.hint_target_pane() == Some(pane) {
                    self.cancel_hints();
                }
                if let Some(entry) = self.panes.borrow().get(&pane) {
                    entry.pane.set_load_state(state);
                }
            }
            BrowserEvent::Frame => {}
            BrowserEvent::Closed { pane } => self.close_pane(pane),
            BrowserEvent::NewWindow { request } => self.create_tab_from_request(request),
            BrowserEvent::AutoInsert { pane, editable } => {
                if editable && self.focused_pane_id() == Some(pane) {
                    let mut keys = self.keys.borrow_mut();
                    if keys.mode == Mode::Normal {
                        keys.mode = Mode::Insert;
                    }
                }
            }
            BrowserEvent::FocusFirstEditable { pane, focused } => {
                if focused {
                    if self.focused_pane_id() == Some(pane) {
                        self.keys.borrow_mut().mode = Mode::Insert;
                    }
                } else {
                    self.set_message("no editable element");
                }
            }
            BrowserEvent::Hints {
                pane,
                request,
                result,
            } => {
                // Drop stale replies (navigation, focus change, new request).
                let Some((pending_pane, pending_request, target)) = self.pending_hints.get() else {
                    return;
                };
                if pending_pane != pane || pending_request != request {
                    return;
                }
                self.pending_hints.set(None);
                let mode = self.keys.borrow().mode;
                if mode != Mode::Hint || self.focused_pane_id() != Some(pane) {
                    self.cancel_hints();
                    return;
                }
                match result {
                    Ok(json) => match hints::parse(&json) {
                        Ok(mut hint_list) => {
                            // Non-`f` variants hint links only.
                            if target != HintTarget::Follow {
                                hint_list.retain(|hint| {
                                    hint.kind == HintKind::Link && hint.href.is_some()
                                });
                            }
                            if hint_list.is_empty() {
                                self.cancel_hints();
                                self.set_message("no hints");
                            } else {
                                let hint_set =
                                    hints::HintSet::new(hint_list, self.config.hint_chars);
                                *self.hints.borrow_mut() = Some(HintState {
                                    pane,
                                    hint_set,
                                    target,
                                });
                            }
                        }
                        Err(error) => {
                            self.cancel_hints();
                            self.set_message(format!("hints: {error}"));
                        }
                    },
                    Err(error) => {
                        self.cancel_hints();
                        self.set_message(format!("hints: {error}"));
                    }
                }
            }
        }
        self.window.request_redraw();
    }

    // ---------------------------------------------------------------------
    // Actions
    // ---------------------------------------------------------------------

    fn set_message(&self, message: impl Into<String>) {
        *self.message.borrow_mut() = Some((message.into(), Instant::now() + MESSAGE_DURATION));
        self.window.request_redraw();
    }

    fn current_message(&self) -> Option<String> {
        match &*self.message.borrow() {
            Some((text, deadline)) if Instant::now() < *deadline => Some(text.clone()),
            _ => None,
        }
    }

    fn reset_input(&self) {
        self.cancel_hints();
        self.keys.borrow_mut().reset();
        self.forwarded_keys.borrow_mut().clear();
        self.sequence_deadline.set(None);
        self.prefix_deadline.set(None);
    }

    fn focused_host(&self) -> Option<String> {
        let url = self.focused_url()?;
        Url::parse(&url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
    }

    fn is_passthrough(&self) -> bool {
        self.focused_host()
            .is_some_and(|host| keymap::is_passthrough(&host, self.config.passthrough_sites))
    }

    fn with_focused_pane(&self, f: impl FnOnce(&Pane)) {
        let Some(pane_id) = self.focused_pane_id() else {
            return;
        };
        let panes = self.panes.borrow();
        if let Some(entry) = panes.get(&pane_id) {
            f(&entry.pane);
        }
    }

    /// Layout of the active tab, including visible floating panes.
    fn layout_for(&self, tab: &Tab, content: Rect) -> Vec<(PaneId, Rect, Layer)> {
        layout::compute_layout(
            tab,
            &self.global_floating.borrow(),
            self.floating_visible.get(),
            content,
        )
    }

    fn focused_pane_rect(&self) -> Option<(PaneId, Rect)> {
        let content = self.content_rect();
        let tabs = self.tabs.borrow();
        let tab = tabs.get(self.active_tab.get())?;
        self.layout_for(tab, content)
            .into_iter()
            .find(|(pane_id, _, _)| *pane_id == tab.focused)
            .map(|(pane_id, rect, _)| (pane_id, rect))
    }

    fn scroll_focused(&self, delta_x: f32, delta_y: f32) {
        let Some((pane_id, rect)) = self.focused_pane_rect() else {
            return;
        };
        let panes = self.panes.borrow();
        if let Some(entry) = panes.get(&pane_id) {
            entry.pane.notify_wheel(
                rect.width() / 2.0,
                rect.height() / 2.0,
                delta_x as f64,
                delta_y as f64,
                false,
            );
        }
    }

    fn forward_to_focused(&self, event: &WinitKeyEvent) {
        let Some(pane_id) = self.focused_pane_id() else {
            return;
        };
        let panes = self.panes.borrow();
        if let Some(entry) = panes.get(&pane_id) {
            entry.pane.notify_key(event, self.modifiers.get());
        }
    }

    fn dispatch(&self, action: Action) {
        match action {
            Action::OpenPrompt(prefill) => {
                let text = match prefill {
                    PromptPrefill::Empty => String::new(),
                    PromptPrefill::Open => "open ".to_string(),
                    PromptPrefill::TabOpen => "tabopen ".to_string(),
                    PromptPrefill::OpenCurrent => {
                        format!("open {}", self.focused_url().unwrap_or_default())
                    }
                };
                let mut keys = self.keys.borrow_mut();
                keys.mode = Mode::Command;
                keys.command = Some(CommandLine::with_text(text));
                keys.pending.clear();
                drop(keys);
                self.sequence_deadline.set(None);
                self.prefix_deadline.set(None);
            }
            Action::CancelPrompt => {
                self.reset_input();
            }
            Action::SubmitPrompt(text) => {
                self.reset_input();
                match commands::parse_prompt(&text, &self.config) {
                    Ok(command) => self.execute(command.into_action()),
                    Err(message) => self.set_message(message),
                }
            }
            other => self.execute(other),
        }
        self.window.request_redraw();
    }

    fn execute(&self, action: Action) {
        match action {
            Action::Open(target) => {
                let panes = self.panes.borrow();
                if let Some(pane_id) = self.focused_pane_id()
                    && let Some(entry) = panes.get(&pane_id)
                {
                    self.browser.load(&entry.pane, &target);
                }
            }
            Action::TabOpen(target) => self.create_tab(target),
            Action::NewTab => self.create_tab(NavTarget::StartPage),
            Action::NextTab => self.switch_tab(1),
            Action::PrevTab => self.switch_tab(-1),
            Action::GoToTab(index) => self.set_active_tab(index),
            Action::CloseTab => self.close_active_tab(),
            Action::Split(target) => {
                if self.split_focused(target, SplitAxis::Vertical).is_err() {
                    self.set_message("pane too small to split");
                }
            }
            Action::VSplit(target) => {
                if self.split_focused(target, SplitAxis::Horizontal).is_err() {
                    self.set_message("pane too small to split");
                }
            }
            Action::Float(target) => self.create_floating(target, false),
            Action::GFloat(target) => self.create_floating(target, true),
            Action::Quit => self.quit.set(true),
            Action::ScrollDown => self.scroll_focused(0.0, -self.config.scroll_step_px),
            Action::ScrollUp => self.scroll_focused(0.0, self.config.scroll_step_px),
            Action::ScrollLeft => self.scroll_focused(self.config.scroll_step_px, 0.0),
            Action::ScrollRight => self.scroll_focused(-self.config.scroll_step_px, 0.0),
            Action::HalfPageDown => {
                let height = self
                    .focused_pane_rect()
                    .map(|(_, rect)| rect.height())
                    .unwrap_or(0.0);
                self.scroll_focused(0.0, -height / 2.0);
            }
            Action::HalfPageUp => {
                let height = self
                    .focused_pane_rect()
                    .map(|(_, rect)| rect.height())
                    .unwrap_or(0.0);
                self.scroll_focused(0.0, height / 2.0);
            }
            Action::ScrollToTop => self.with_focused_pane(Pane::scroll_to_top),
            Action::ScrollToBottom => self.with_focused_pane(Pane::scroll_to_bottom),
            Action::HistoryBack => self.with_focused_pane(Pane::go_back),
            Action::HistoryForward => self.with_focused_pane(Pane::go_forward),
            Action::Reload => self.with_focused_pane(Pane::reload),
            Action::FocusFirstEditable => self.with_focused_pane(Pane::focus_first_editable),
            Action::BlurActiveElement => self.with_focused_pane(Pane::blur_active_element),
            Action::FollowHints => self.start_hints(HintTarget::Follow),
            Action::HintNewTab { background } => self.start_hints(if background {
                HintTarget::NewTabBackground
            } else {
                HintTarget::NewTabFocused
            }),
            Action::HintSplit { axis } => self.start_hints(HintTarget::Split(axis)),
            Action::HintFloat { global } => self.start_hints(if global {
                HintTarget::FloatGlobal
            } else {
                HintTarget::FloatTab
            }),
            Action::NewTabFloat => self.create_floating(NavTarget::StartPage, false),
            Action::NewGlobalFloat => self.create_floating(NavTarget::StartPage, true),
            Action::ToggleFloat => self.toggle_float(),
            Action::ToggleFloatScope => self.toggle_float_scope(),
            Action::ToggleFloatingVisible => self.toggle_floating_visible(),
            Action::EnterMoveMode => self.enter_move_mode(),
            Action::MoveFloating { direction, fine } => self.move_floating(direction, fine),
            Action::SplitPane { axis } => {
                let requested = match axis {
                    Axis::Horizontal => SplitAxis::Horizontal,
                    Axis::Vertical => SplitAxis::Vertical,
                };
                if self.split_focused(NavTarget::StartPage, requested).is_err() {
                    self.set_message("pane too small to split");
                }
            }
            Action::FocusDirection(direction) => self.focus_directional(direction),
            Action::FocusNextPane => self.focus_next_pane(),
            Action::ClosePane => {
                if let Some(pane_id) = self.focused_pane_id() {
                    self.close_pane(pane_id);
                }
            }
            Action::ToggleZoom => self.toggle_zoom(),
            Action::EnterResizeMode => {
                let mut keys = self.keys.borrow_mut();
                keys.mode = Mode::Resize;
                keys.pending.clear();
                keys.command = None;
                drop(keys);
                self.sequence_deadline.set(None);
                self.prefix_deadline.set(None);
            }
            Action::ResizeFocused { direction, fine } => self.resize_focused(direction, fine),
            Action::OpenPrompt(_) | Action::CancelPrompt | Action::SubmitPrompt(_) => {
                self.dispatch(action);
            }
        }
    }

    // ---------------------------------------------------------------------
    // Input
    // ---------------------------------------------------------------------

    fn on_key(&self, event: &WinitKeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }

        let modifiers = self.modifiers.get();
        let Some(key) = key_from_winit(event, modifiers) else {
            return;
        };

        let mode = self.keys.borrow().mode;
        if mode == Mode::Hint {
            if event.state == ElementState::Pressed {
                self.handle_hint_key(key);
            }
            return;
        }

        if event.state == ElementState::Released {
            self.on_key_release(key, event);
            return;
        }

        let passthrough = self.is_passthrough();
        let mut keys = self.keys.borrow_mut();
        let before_mode = keys.mode;
        let outcome = keymap::handle(
            key,
            &mut keys,
            HandleOptions {
                prefix: self.config.prefix,
                passthrough,
            },
        );
        let mode = keys.mode;
        let pending_empty = keys.pending.is_empty();
        drop(keys);

        let now = Instant::now();
        if mode == Mode::Prefix {
            if before_mode != Mode::Prefix {
                self.prefix_deadline.set(Some(now + PREFIX_TIMEOUT));
            }
        } else {
            self.prefix_deadline.set(None);
        }
        if pending_empty {
            self.sequence_deadline.set(None);
        } else {
            self.sequence_deadline.set(Some(now + SEQUENCE_TIMEOUT));
        }

        match outcome {
            Outcome::Action(action) => self.dispatch(action),
            Outcome::Forward => {
                self.forwarded_keys.borrow_mut().insert(key);
                self.forward_to_focused(event);
            }
            Outcome::Consumed => {}
        }

        self.window.request_redraw();
    }

    fn on_key_release(&self, key: Key, event: &WinitKeyEvent) {
        // Only keys whose key-down reached the page get a key-up. This keeps
        // browser-consumed keys entirely private to the browser (spec §7.1).
        let was_forwarded = self.forwarded_keys.borrow_mut().remove(&key);
        if was_forwarded {
            self.forward_to_focused(event);
        }
    }

    // ---------------------------------------------------------------------
    // Link hints
    // ---------------------------------------------------------------------

    fn start_hints(&self, target: HintTarget) {
        let Some(pane_id) = self.focused_pane_id() else {
            return;
        };
        self.reset_input();
        if self.config.hint_chars.is_empty() {
            self.set_message("no hint characters configured");
            return;
        }

        let request = self.hint_request_id.get().wrapping_add(1);
        self.hint_request_id.set(request);
        self.pending_hints.set(Some((pane_id, request, target)));
        {
            let mut keys = self.keys.borrow_mut();
            keys.mode = Mode::Hint;
            keys.pending.clear();
            keys.command = None;
        }

        let panes = self.panes.borrow();
        if let Some(entry) = panes.get(&pane_id) {
            entry.pane.collect_hints(request);
        }
        self.window.request_redraw();
    }

    fn cancel_hints(&self) {
        self.pending_hints.set(None);
        self.hints.borrow_mut().take();
        let mode = self.keys.borrow().mode;
        if mode == Mode::Hint {
            let mut keys = self.keys.borrow_mut();
            keys.mode = Mode::Normal;
            keys.pending.clear();
        }
        self.window.request_redraw();
    }

    fn handle_hint_key(&self, key: Key) {
        match key {
            Key::Esc => self.cancel_hints(),
            Key::Backspace => {
                if let Some(state) = self.hints.borrow_mut().as_mut() {
                    state.hint_set.backspace();
                    self.window.request_redraw();
                }
            }
            Key::Char(character) => {
                let character = character.to_ascii_lowercase();
                if !self.config.hint_chars.contains(character) {
                    return;
                }

                let activation = {
                    let mut hints = self.hints.borrow_mut();
                    let Some(state) = hints.as_mut() else {
                        return;
                    };
                    state.hint_set.push_char(character);
                    let matches = state.hint_set.matching_indices();
                    if matches.len() == 1 {
                        let hint = &state.hint_set.hints[matches[0]];
                        Some((
                            state.pane,
                            hint.index,
                            hint.kind,
                            hint.href.clone(),
                            state.target,
                        ))
                    } else {
                        None
                    }
                };

                if let Some((pane, index, kind, href, target)) = activation {
                    self.activate_hint(pane, index, kind, href, target);
                } else {
                    self.window.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn activate_hint(
        &self,
        pane_id: PaneId,
        index: usize,
        kind: HintKind,
        href: Option<String>,
        target: HintTarget,
    ) {
        if target != HintTarget::Follow {
            self.cancel_hints();
            let Some(href) = href else {
                self.set_message("hint has no URL");
                return;
            };
            let url = match Url::parse(&href) {
                Ok(url) => url,
                Err(error) => {
                    self.set_message(format!("invalid hint URL: {error}"));
                    return;
                }
            };
            match target {
                HintTarget::NewTabFocused => self.create_tab(NavTarget::Url(url)),
                HintTarget::NewTabBackground => self.create_tab_inactive(NavTarget::Url(url)),
                HintTarget::Split(axis) => {
                    if self
                        .split_focused(NavTarget::Url(url.clone()), axis)
                        .is_err()
                    {
                        if axis == SplitAxis::Auto {
                            self.create_tab(NavTarget::Url(url));
                            self.set_message("pane too small; opened in a new tab");
                        } else {
                            self.set_message("pane too small to split");
                        }
                    }
                }
                HintTarget::FloatTab => self.create_floating(NavTarget::Url(url), false),
                HintTarget::FloatGlobal => self.create_floating(NavTarget::Url(url), true),
                HintTarget::Follow => {}
            }
            return;
        }

        self.cancel_hints();
        let panes = self.panes.borrow();
        let Some(entry) = panes.get(&pane_id) else {
            return;
        };
        match kind {
            HintKind::Input => {
                entry.pane.activate_hint(index, true);
                self.keys.borrow_mut().mode = Mode::Insert;
            }
            HintKind::Link | HintKind::Other => entry.pane.activate_hint(index, false),
        }
        self.window.request_redraw();
    }

    fn hint_target_pane(&self) -> Option<PaneId> {
        self.pending_hints
            .get()
            .map(|(pane, _, _)| pane)
            .or_else(|| self.hints.borrow().as_ref().map(|state| state.pane))
    }

    fn build_hint_overlay(&self) -> Option<HintOverlay> {
        let hints = self.hints.borrow();
        let state = hints.as_ref()?;
        if self.focused_pane_id() != Some(state.pane) {
            return None;
        }
        let (_, pane_rect) = self.focused_pane_rect()?;
        let panes = self.panes.borrow();
        let scale = panes.get(&state.pane)?.pane.css_to_logical_scale();
        let matched = state.hint_set.matched_len();
        let labels = state
            .hint_set
            .matching_indices()
            .into_iter()
            .map(|index| {
                let hint = &state.hint_set.hints[index];
                HintLabel {
                    rect: hints::map_rect(hint.rect, pane_rect.min, scale),
                    label: state.hint_set.labels[index].clone(),
                    matched,
                }
            })
            .collect();
        Some(HintOverlay { labels })
    }

    fn pane_at(&self, position: PhysicalPosition<f64>) -> Option<(PaneId, f32, f32)> {
        let logical = position.to_logical::<f32>(self.scale_factor());
        let point = pos2(logical.x, logical.y);
        let content = self.content_rect();
        let tabs = self.tabs.borrow();
        let tab = tabs.get(self.active_tab.get())?;

        // Topmost panes win hover/click hit-testing.
        for (pane_id, rect, _layer) in self.layout_for(tab, content).into_iter().rev() {
            if rect.contains(point) {
                return Some((pane_id, logical.x - rect.min.x, logical.y - rect.min.y));
            }
        }
        None
    }

    fn on_cursor_moved(&self, position: PhysicalPosition<f64>) {
        self.cursor.set(Some(position));
        if self.keys.borrow().help.is_some() {
            return;
        }
        let Some((pane_id, x, y)) = self.pane_at(position) else {
            return;
        };
        if let Some(entry) = self.panes.borrow().get(&pane_id) {
            entry.pane.notify_mouse_move(x, y);
        }
    }

    fn on_mouse_button(&self, state: ElementState, button: WinitMouseButton) {
        let help_open = self.keys.borrow().help.is_some();
        if help_open {
            return;
        }
        // Clicking while hinting cancels the (now stale) labels.
        let hinting = self.keys.borrow().mode == Mode::Hint;
        if hinting {
            self.cancel_hints();
        }
        let Some(position) = self.cursor.get() else {
            return;
        };
        let Some((pane_id, x, y)) = self.pane_at(position) else {
            return;
        };

        let mut needs_layout = false;
        if state == ElementState::Pressed {
            let active = self.active_tab.get();
            let previous = self.tabs.borrow().get(active).map(|tab| tab.focused);
            self.set_focus(pane_id);
            if previous != Some(pane_id) {
                self.reset_input();
                needs_layout = true;
            }
            // Clicking a floating pane also raises it in its own z-order.
            if matches!(
                self.pane_location(pane_id),
                Some(PaneLocation::TabFloat(..)) | Some(PaneLocation::GlobalFloat(..))
            ) {
                needs_layout = true;
            }
        }

        let panes = self.panes.borrow();
        let Some(entry) = panes.get(&pane_id) else {
            return;
        };
        entry.pane.notify_mouse_button(
            state == ElementState::Pressed,
            browser_mouse_button(button),
            x,
            y,
        );

        if button == WinitMouseButton::Left {
            entry.pane.check_auto_insert();
        }

        if needs_layout {
            self.relayout();
        } else {
            self.window.request_redraw();
        }
    }

    fn on_wheel(&self, delta: MouseScrollDelta) {
        let help_open = self.keys.borrow().help.is_some();
        if help_open {
            return;
        }
        // Scrolling invalidates the collected label positions.
        let hinting = self.keys.borrow().mode == Mode::Hint;
        if hinting {
            self.cancel_hints();
        }
        let Some(position) = self.cursor.get() else {
            return;
        };
        let Some((pane_id, x, y)) = self.pane_at(position) else {
            return;
        };
        if let Some(entry) = self.panes.borrow().get(&pane_id) {
            entry.pane.notify_wheel_from_winit(x, y, delta);
        }
    }

    // ---------------------------------------------------------------------
    // Drawing
    // ---------------------------------------------------------------------

    fn draw(&self) {
        if let Err(message) = self.renderer.make_current() {
            self.set_message(message);
            return;
        }

        let content = self.content_rect();
        let mut blits: Vec<(Rect, BlitCallback)> = Vec::new();
        let mut focus_rect = None;
        let mut float_frames: Vec<ui::FloatFrame> = Vec::new();

        {
            let tabs = self.tabs.borrow();
            let panes = self.panes.borrow();
            let Some(tab) = tabs.get(self.active_tab.get()) else {
                return;
            };
            for (pane_id, rect, layer) in self.layout_for(tab, content) {
                if pane_id == tab.focused {
                    focus_rect = Some(rect);
                }
                if let Some(entry) = panes.get(&pane_id) {
                    let target = entry.target_size.get();
                    if target != entry.size.get() {
                        entry.pane.resize(target);
                        entry.size.set(target);
                    }
                    entry.pane.paint();
                    if let Some(callback) = entry.pane.blit_callback() {
                        blits.push((rect, callback));
                    }
                    if layer != Layer::Tiled {
                        let title = entry
                            .pane
                            .title()
                            .filter(|title| !title.is_empty())
                            .unwrap_or_else(|| entry.pane.display_url());
                        float_frames.push(ui::FloatFrame {
                            rect,
                            title,
                            global: layer == Layer::GlobalFloating,
                        });
                    }
                }
            }
        }

        let tab_labels: Vec<(usize, String, bool)> = {
            let tabs = self.tabs.borrow();
            let panes = self.panes.borrow();
            let active = self.active_tab.get();
            tabs.iter()
                .enumerate()
                .map(|(index, tab)| {
                    let title = panes.get(&tab.focused).map(|entry| {
                        entry
                            .pane
                            .title()
                            .filter(|title| !title.is_empty())
                            .unwrap_or_else(|| entry.pane.display_url())
                    });
                    let title = title
                        .filter(|title| !title.is_empty())
                        .unwrap_or_else(|| "New Tab".to_string());
                    (index, title, index == active)
                })
                .collect()
        };

        let (url, load) = self
            .focused_pane_id()
            .and_then(|pane_id| {
                self.panes
                    .borrow()
                    .get(&pane_id)
                    .map(|entry| (entry.pane.display_url(), entry.pane.load_state()))
            })
            .unwrap_or_else(|| (String::new(), LoadState::Complete));

        let hint_overlay = self.build_hint_overlay();
        let zoomed = self
            .tabs
            .borrow()
            .get(self.active_tab.get())
            .is_some_and(|tab| tab.zoomed.is_some());
        let keys = self.keys.borrow();
        let mode = if keys.mode == Mode::Normal && self.is_passthrough() {
            "NORMAL·PASS"
        } else {
            keys.mode.label()
        };
        let pending: String = keys
            .pending
            .iter()
            .filter_map(|key| match key {
                Key::Char(character) => Some(*character),
                _ => None,
            })
            .collect();
        let message = self.current_message();
        let help = keys.help;

        let chrome = Chrome {
            tabs: &tab_labels,
            mode,
            pending: &pending,
            zoomed,
            url: &url,
            load: load.label(),
            message: message.as_deref(),
            command: keys.command.as_ref(),
            hints: hint_overlay.as_ref(),
            floats: &float_frames,
            help,
            focus_rect,
        };

        let mut blits = Some(blits);
        self.renderer.paint_frame(&self.window, |ui| {
            ui::paint_background(ui);
            if let Some(blits) = blits.take() {
                for (rect, callback) in blits {
                    render::add_blit(ui, rect, callback);
                }
            }
            ui::draw(ui, &chrome);
        });
    }

    // ---------------------------------------------------------------------
    // winit plumbing
    // ---------------------------------------------------------------------

    fn on_window_event(&self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        self.renderer.on_window_event(&self.window, &event);

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                self.renderer.resize(size);
                self.relayout();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                let scale = self.window.scale_factor() as f32;
                for entry in self.panes.borrow().values() {
                    entry.pane.set_hidpi_scale_factor(scale);
                }
                self.relayout();
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers.set(modifiers.state());
            }
            WindowEvent::KeyboardInput { event, .. } => self.on_key(&event),
            WindowEvent::CursorMoved { position, .. } => self.on_cursor_moved(position),
            WindowEvent::MouseInput { state, button, .. } => self.on_mouse_button(state, button),
            WindowEvent::MouseWheel { delta, .. } => self.on_wheel(delta),
            WindowEvent::Focused(false) => self.forwarded_keys.borrow_mut().clear(),
            _ => {}
        }
    }

    fn on_about_to_wait(&self, event_loop: &ActiveEventLoop) {
        if self.quit.get() {
            event_loop.exit();
            return;
        }

        let now = Instant::now();
        let mut redraw = false;

        if let Some(deadline) = self.sequence_deadline.get()
            && now >= deadline
        {
            self.sequence_deadline.set(None);
            self.keys.borrow_mut().pending.clear();
            redraw = true;
        }

        if let Some(deadline) = self.prefix_deadline.get()
            && now >= deadline
        {
            self.prefix_deadline.set(None);
            let mut keys = self.keys.borrow_mut();
            if keys.mode == Mode::Prefix {
                keys.mode = keys.prefix_previous;
            }
            drop(keys);
            redraw = true;
        }

        let message_deadline = self
            .message
            .borrow()
            .as_ref()
            .map(|(_, deadline)| *deadline);
        if let Some(deadline) = message_deadline
            && now >= deadline
        {
            self.message.borrow_mut().take();
            redraw = true;
        }

        if redraw {
            self.window.request_redraw();
        }

        let mut earliest: Option<Instant> = None;
        for deadline in [
            self.sequence_deadline.get(),
            self.prefix_deadline.get(),
            self.message
                .borrow()
                .as_ref()
                .map(|(_, deadline)| *deadline),
        ]
        .into_iter()
        .flatten()
        {
            earliest = Some(earliest.map_or(deadline, |current| current.min(deadline)));
        }

        match earliest {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

// ---------------------------------------------------------------------------
// Key / mouse conversion
// ---------------------------------------------------------------------------

/// Pure modifier key-downs (Shift, Control, ...) are not keymap input.
///
/// winit delivers them as ordinary key events. Without this filter, pressing
/// Shift before a shifted command (`,%`, `,"`, `` `? ``, `;T`, ...) would be
/// interpreted as an unknown key and cancel Prefix mode or a pending sequence.
fn is_modifier_key(named: &WinitNamedKey) -> bool {
    matches!(
        named,
        WinitNamedKey::Shift
            | WinitNamedKey::Control
            | WinitNamedKey::Alt
            | WinitNamedKey::AltGraph
            | WinitNamedKey::Meta
            | WinitNamedKey::Super
            | WinitNamedKey::Hyper
            | WinitNamedKey::Symbol
    )
}

fn key_from_winit(event: &WinitKeyEvent, modifiers: ModifiersState) -> Option<Key> {
    if let WinitKey::Named(named) = &event.logical_key
        && is_modifier_key(named)
    {
        return None;
    }

    let ctrl = modifiers.control_key();
    let alt = modifiers.alt_key();
    let meta = modifiers.super_key();

    if ctrl
        && let WinitKey::Character(character) = &event.logical_key
        && character.as_str().eq_ignore_ascii_case("u")
    {
        return Some(Key::CtrlU);
    }
    if ctrl || alt || meta {
        return Some(Key::Other);
    }

    let key = match &event.logical_key {
        WinitKey::Named(WinitNamedKey::Enter) => Key::Enter,
        WinitKey::Named(WinitNamedKey::Escape) => Key::Esc,
        // keyboard-types has no named Space; the DOM key is the character " ".
        WinitKey::Named(WinitNamedKey::Space) => Key::Char(' '),
        WinitKey::Named(WinitNamedKey::Backspace) => Key::Backspace,
        WinitKey::Named(WinitNamedKey::ArrowLeft) => Key::Left,
        WinitKey::Named(WinitNamedKey::ArrowRight) => Key::Right,
        WinitKey::Named(WinitNamedKey::ArrowUp) => Key::Up,
        WinitKey::Named(WinitNamedKey::ArrowDown) => Key::Down,
        WinitKey::Character(character) => {
            let text = event
                .text
                .as_ref()
                .map(|text| text.to_string())
                .unwrap_or_else(|| character.to_string());
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(character), None) => Key::Char(character),
                _ => Key::Other,
            }
        }
        _ => Key::Other,
    };
    Some(key)
}

/// Pane ids that can receive focus in a tab, in fallback priority order:
/// tiled, then tab floats, then global floats.
fn tab_candidates(tab: &Tab, global: &[FloatingPane], floating_visible: bool) -> Vec<PaneId> {
    let mut candidates = layout::tiled_pane_ids(tab.tiled.as_ref());
    if floating_visible {
        candidates.extend(tab.floating.iter().map(|floating| floating.pane));
        candidates.extend(global.iter().map(|floating| floating.pane));
    }
    candidates
}

fn move_norm(norm: &mut NormRect, direction: Direction, step: f32) {
    match direction {
        Direction::Left => norm.x -= step,
        Direction::Right => norm.x += step,
        Direction::Up => norm.y -= step,
        Direction::Down => norm.y += step,
    }
    layout::clamp_float_position(norm);
}

fn resize_norm(
    norm: &mut NormRect,
    direction: Direction,
    step: f32,
    content: Rect,
    min: (f32, f32),
) {
    match direction {
        Direction::Left => norm.w -= step,
        Direction::Right => norm.w += step,
        Direction::Up => norm.h -= step,
        Direction::Down => norm.h += step,
    }
    layout::clamp_float_size(norm, content, min);
}

fn fallback_focus(tab: &Tab, candidates: &[PaneId]) -> Option<PaneId> {
    tab.focus_mru
        .iter()
        .copied()
        .find(|pane| candidates.contains(pane))
        .or_else(|| candidates.first().copied())
}

fn browser_mouse_button(button: WinitMouseButton) -> BrowserMouseButton {
    match button {
        WinitMouseButton::Left => BrowserMouseButton::Primary,
        WinitMouseButton::Right => BrowserMouseButton::Secondary,
        WinitMouseButton::Middle => BrowserMouseButton::Auxiliary,
        WinitMouseButton::Back => BrowserMouseButton::Back,
        WinitMouseButton::Forward => BrowserMouseButton::Forward,
        WinitMouseButton::Other(value) => BrowserMouseButton::Other(value),
    }
}

// ---------------------------------------------------------------------------
// winit ApplicationHandler
// ---------------------------------------------------------------------------

pub enum App {
    Initial {
        waker: Waker,
        initial: Option<String>,
    },
    Running(Rc<AppState>),
}

impl App {
    pub fn new(waker: Waker, initial: Option<String>) -> Self {
        Self::Initial { waker, initial }
    }
}

impl ApplicationHandler<WakerEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Self::Initial { waker, initial } = self {
            let waker = waker.clone();
            let initial = initial.clone();
            match start(event_loop, waker, initial) {
                Ok(state) => *self = Self::Running(state),
                Err(error) => {
                    log::error!("failed to start simple-browser: {error}");
                    event_loop.exit();
                }
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: WakerEvent) {
        if let Self::Running(state) = self {
            state.browser.spin_event_loop();
            state.window.request_redraw();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        if let Self::Running(state) = self {
            state.on_window_event(event_loop, event);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Self::Running(state) = self {
            state.on_about_to_wait(event_loop);
        }
    }
}

fn start(
    event_loop: &ActiveEventLoop,
    waker: Waker,
    initial: Option<String>,
) -> Result<Rc<AppState>, String> {
    let window = event_loop
        .create_window(
            Window::default_attributes()
                .with_title("simple-browser")
                .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 800.0)),
        )
        .map_err(|error| format!("failed to create window: {error}"))?;

    let renderer = Renderer::new(event_loop, &window)?;
    let browser = Browser::new(renderer.window_context(), Box::new(waker))?;

    let config = Config::default();
    let initial = initial.map(|input| commands::normalize_url(&input, &config));

    let state = Rc::new(AppState::new(config, window, renderer, browser, initial));

    let weak = Rc::downgrade(&state);
    let sink: EventSink = Rc::new(move |event| {
        if let Some(state) = weak.upgrade() {
            state.on_browser_event(event);
        }
    });
    if state.sink.set(sink).is_err() {
        return Err("event sink already installed".to_string());
    }

    state.startup();
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_keys_are_not_keymap_input() {
        for key in [
            WinitNamedKey::Shift,
            WinitNamedKey::Control,
            WinitNamedKey::Alt,
            WinitNamedKey::AltGraph,
            WinitNamedKey::Meta,
            WinitNamedKey::Super,
            WinitNamedKey::Hyper,
            WinitNamedKey::Symbol,
        ] {
            assert!(is_modifier_key(&key));
        }
        assert!(!is_modifier_key(&WinitNamedKey::Enter));
        assert!(!is_modifier_key(&WinitNamedKey::Escape));
    }
}
