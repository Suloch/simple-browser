//! egui chrome: the top status bar, command prompt and focus border
//! (spec §5). Drawn directly with a painter so pane rects and the bar share
//! one deterministic geometry.

use egui::{Align2, Color32, FontId, Rect, Stroke, StrokeKind, pos2};

use crate::keymap::{CommandLine, HelpKind};

pub const STATUS_HEIGHT: f32 = 24.0;

const BAR_BG: Color32 = Color32::from_rgb(30, 30, 38);
const BAR_FG: Color32 = Color32::from_rgb(210, 214, 222);
const DIM: Color32 = Color32::from_rgb(140, 146, 158);
const ACCENT: Color32 = Color32::from_rgb(110, 180, 255);
const MESSAGE: Color32 = Color32::from_rgb(240, 200, 90);
const FOCUS: Color32 = Color32::from_rgb(80, 160, 255);

pub struct HintLabel {
    /// Where the hint's element starts, in logical window pixels.
    pub rect: Rect,
    pub label: String,
    /// Number of typed characters to highlight.
    pub matched: usize,
}

pub struct HintOverlay {
    pub labels: Vec<HintLabel>,
}

/// Decoration for one visible floating pane.
pub struct FloatFrame {
    pub rect: Rect,
    pub title: String,
    pub global: bool,
}

pub struct Chrome<'a> {
    /// `(index, title, active)` for each tab, in display order.
    pub tabs: &'a [(usize, String, bool)],
    pub mode: &'a str,
    /// Pending multi-key sequence, e.g. `g`.
    pub pending: &'a str,
    pub zoomed: bool,
    pub url: &'a str,
    pub load: &'a str,
    pub message: Option<&'a str>,
    pub command: Option<&'a CommandLine>,
    pub hints: Option<&'a HintOverlay>,
    pub floats: &'a [FloatFrame],
    pub help: Option<HelpKind>,
    pub focus_rect: Option<Rect>,
}

/// Fill the whole window behind the panes. Must be added before pane blits.
pub fn paint_background(ui: &mut egui::Ui) {
    let screen = ui.ctx().content_rect();
    ui.painter()
        .rect_filled(screen, 0.0, Color32::from_rgb(18, 18, 22));
}

pub fn draw(ui: &mut egui::Ui, chrome: &Chrome<'_>) {
    let screen = ui.ctx().content_rect();

    for frame in chrome.floats {
        draw_float(ui, frame);
    }

    let painter = ui.painter();
    let font = FontId::monospace(12.0);

    if let Some(rect) = chrome.focus_rect {
        painter.rect_stroke(
            rect.shrink(1.0),
            0.0,
            Stroke::new(2.0_f32, FOCUS),
            StrokeKind::Inside,
        );
    }

    let bar = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(screen.width(), STATUS_HEIGHT));
    painter.rect_filled(bar, 0.0, BAR_BG);

    if let Some(command) = chrome.command {
        // Command mode replaces the status line with `:` + the editable text.
        let prefix = ":";
        let cursor_text = format!("{prefix}{}", &command.text[..command.cursor]);
        let cursor_galley = painter.layout_no_wrap(cursor_text, font.clone(), BAR_FG);
        let cursor_x = 8.0 + cursor_galley.size().x;

        painter.text(
            pos2(8.0, 5.0),
            Align2::LEFT_TOP,
            format!("{prefix}{}", command.text),
            font.clone(),
            BAR_FG,
        );
        painter.line_segment(
            [pos2(cursor_x, 4.0), pos2(cursor_x, 20.0)],
            Stroke::new(1.0_f32, ACCENT),
        );

        painter.text(
            pos2(screen.width() - 8.0, 5.0),
            Align2::RIGHT_TOP,
            "COMMAND",
            font,
            MESSAGE,
        );
        return;
    }

    // Left: tab list.
    let mut x = 8.0;
    for (index, title, active) in chrome.tabs {
        let suffix = if *active { "*" } else { "" };
        let label = format!("{index}:{}{suffix}", truncate(title, 24));
        let color = if *active { ACCENT } else { DIM };
        let galley = painter.layout_no_wrap(label, font.clone(), color);
        let width = galley.size().x;
        painter.galley(pos2(x, 5.0), galley, color);
        x += width + 12.0;
    }

    // Right: transient message, or mode / load / URL.
    let (text, color) = match chrome.message {
        Some(message) => (message.to_string(), MESSAGE),
        None => {
            let load = if chrome.load.is_empty() {
                String::new()
            } else {
                format!("{} ", chrome.load)
            };
            let mut status = String::new();
            if chrome.zoomed {
                status.push_str("[Z] ");
            }
            status.push_str(chrome.mode);
            if !chrome.pending.is_empty() {
                status.push(' ');
                status.push_str(chrome.pending);
            }
            (
                format!("{}  {}{}", status, load, truncate(chrome.url, 90)),
                BAR_FG,
            )
        }
    };
    painter.text(
        pos2(screen.width() - 8.0, 5.0),
        Align2::RIGHT_TOP,
        text,
        font,
        color,
    );

    if let Some(hints) = chrome.hints {
        draw_hints(ui, hints);
    }
    if let Some(kind) = chrome.help {
        draw_help(ui, kind);
    }
}

const FLOAT_BORDER: Color32 = Color32::from_rgb(110, 150, 190);
const GLOBAL_FLOAT_BORDER: Color32 = Color32::from_rgb(220, 170, 80);
const FLOAT_TITLE_BG: Color32 = Color32::from_black_alpha(180);
const FLOAT_TEXT: Color32 = Color32::from_rgb(235, 238, 245);

fn draw_float(ui: &mut egui::Ui, frame: &FloatFrame) {
    let painter = ui.painter();
    let offset = 4.0;
    let shadow = Color32::from_black_alpha(80);

    // Draw the shadow only *outside* the float. A translated filled rect would
    // overlap the pane and dim the page rendered underneath it.
    painter.rect_filled(
        Rect::from_min_max(
            pos2(frame.rect.left() + offset, frame.rect.bottom()),
            pos2(frame.rect.right() + offset, frame.rect.bottom() + offset),
        ),
        0.0,
        shadow,
    );
    painter.rect_filled(
        Rect::from_min_max(
            pos2(frame.rect.right(), frame.rect.top() + offset),
            pos2(frame.rect.right() + offset, frame.rect.bottom() + offset),
        ),
        0.0,
        shadow,
    );
    painter.rect_stroke(
        frame.rect,
        2.0,
        Stroke::new(2.0_f32, Color32::from_black_alpha(60)),
        StrokeKind::Outside,
    );

    let border = if frame.global {
        GLOBAL_FLOAT_BORDER
    } else {
        FLOAT_BORDER
    };
    painter.rect_stroke(
        frame.rect,
        2.0,
        Stroke::new(1.5_f32, border),
        StrokeKind::Inside,
    );

    let strip_height = 18.0_f32.min(frame.rect.height());
    let strip = Rect::from_min_size(frame.rect.min, egui::vec2(frame.rect.width(), strip_height));
    painter.rect_filled(strip, 0.0, FLOAT_TITLE_BG);

    let title = if frame.global {
        format!("◆ {}", frame.title)
    } else {
        frame.title.clone()
    };
    let max_chars = ((frame.rect.width() / 7.0) as usize).max(4);
    painter.text(
        strip.min + egui::vec2(6.0, 3.0),
        Align2::LEFT_TOP,
        truncate(&title, max_chars),
        FontId::monospace(12.0),
        FLOAT_TEXT,
    );
}

const HINT_BG: Color32 = Color32::from_rgb(255, 210, 80);
const HINT_BORDER: Color32 = Color32::from_rgb(90, 70, 10);
const HINT_TEXT: Color32 = Color32::from_rgb(20, 20, 20);
const HINT_MATCHED: Color32 = Color32::from_rgb(170, 30, 30);

fn draw_hints(ui: &mut egui::Ui, hints: &HintOverlay) {
    let painter = ui.painter();
    let font = FontId::monospace(13.0);
    let screen = ui.ctx().content_rect();
    let padding = 3.0;

    for hint in &hints.labels {
        let full = painter.layout_no_wrap(hint.label.clone(), font.clone(), HINT_TEXT);
        let size = full.size() + egui::vec2(padding * 2.0, padding * 2.0);
        let mut pos = hint.rect.min + egui::vec2(1.0, 1.0);
        pos.x = pos.x.clamp(0.0, (screen.width() - size.x).max(0.0));
        pos.y = pos.y.clamp(0.0, (screen.height() - size.y).max(0.0));

        let box_rect = Rect::from_min_size(pos, size);
        painter.rect_filled(box_rect, 3.0, HINT_BG);
        painter.rect_stroke(
            box_rect,
            3.0,
            Stroke::new(1.0_f32, HINT_BORDER),
            StrokeKind::Inside,
        );

        let characters: Vec<char> = hint.label.chars().collect();
        let prefix: String = characters.iter().take(hint.matched).collect();
        let rest: String = characters.iter().skip(hint.matched).collect();
        let text_pos = pos + egui::vec2(padding, padding);
        let mut x = text_pos.x;
        if !prefix.is_empty() {
            let galley = painter.layout_no_wrap(prefix, font.clone(), HINT_MATCHED);
            x += galley.size().x;
            painter.galley(text_pos, galley, HINT_MATCHED);
        }
        if !rest.is_empty() {
            let galley = painter.layout_no_wrap(rest, font.clone(), HINT_TEXT);
            painter.galley(pos2(x, text_pos.y), galley, HINT_TEXT);
        }
    }
}

const NORMAL_HELP: &[(&str, &str)] = &[
    ("j / k", "Scroll down / up"),
    ("h / l", "Scroll left / right"),
    ("d / u", "Half page down / up"),
    ("gg / G", "Scroll to top / bottom"),
    ("H / L", "History back / forward"),
    ("r", "Reload"),
    ("i", "Insert mode"),
    ("gi", "Focus first editable element"),
    ("o / O", "Open URL / open in new tab"),
    ("go", "Edit the current URL"),
    (":", "Command prompt"),
    ("f", "Link hints"),
    (
        ";t / ;T",
        "Hint: open link in a new tab (foreground / background)",
    ),
    ("F", "Hint: open link in a new split (auto axis)"),
    (
        ";v / ;s",
        "Hint: open link in a side-by-side / stacked split",
    ),
    (";w / ;g", "Hint: open link in a tab / global floating pane"),
    ("Esc", "Forward to page / cancel sequence"),
];

const PREFIX_HELP: &[(&str, &str)] = &[
    ("c", "New tab"),
    ("n / p", "Next / previous tab"),
    ("0–9", "Go to tab N"),
    ("&", "Close tab"),
    ("% / \"", "Split side by side / stacked"),
    ("h j k l", "Focus pane left/down/up/right"),
    ("o", "Cycle pane focus"),
    ("x", "Close pane"),
    ("z", "Toggle zoom"),
    ("r", "Resize mode"),
    (
        "Resize: h/l/j/k",
        "Move border 5% (H/L/J/K move 1%); Esc/Enter exits",
    ),
    ("f / g", "New tab floating / global floating pane"),
    ("F", "Float focused pane / re-tile a floating pane"),
    ("G", "Move floating pane between tab and global"),
    ("W", "Show/hide all floating panes"),
    ("m", "Move mode"),
    ("?", "This help"),
    ("`", "Send a literal backtick"),
    ("Esc", "Cancel prefix"),
];

fn draw_help(ui: &mut egui::Ui, kind: HelpKind) {
    let (title, bindings) = match kind {
        HelpKind::Normal => ("Page navigation", NORMAL_HELP),
        HelpKind::Prefix => ("Window management", PREFIX_HELP),
    };

    let screen = ui.ctx().content_rect();
    ui.painter()
        .rect_filled(screen, 0.0, Color32::from_black_alpha(140));

    egui::Window::new(title)
        .id(egui::Id::new(("help", kind == HelpKind::Prefix)))
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            egui::Grid::new(("help-grid", kind == HelpKind::Prefix))
                .num_columns(2)
                .spacing([28.0, 5.0])
                .show(ui, |ui| {
                    for (key, action) in bindings {
                        ui.monospace(*key);
                        ui.label(*action);
                        ui.end_row();
                    }
                });
            ui.separator();
            ui.label("Press ? or Esc to close.");
        });
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut truncated: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        truncated.push('…');
        truncated
    }
}
