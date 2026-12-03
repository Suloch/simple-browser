//! Link-hint labels, filtering and coordinate mapping (spec §7.4).
//!
//! Pure module: the JS side produces JSON, this module parses it and turns it
//! into labels and logical-pixel positions. No Servo or winit dependencies.

use egui::{Rect, pos2, vec2};
use serde::Deserialize;

/// Viewport-relative rectangle in CSS pixels, as produced by `getBoundingClientRect`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct CssRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintKind {
    Link,
    /// Text-like input, textarea, select or contenteditable: focus + Insert.
    Input,
    /// Anything else interactive: click it.
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    /// Index into `window.__sbHints` in the page.
    pub index: usize,
    pub rect: CssRect,
    pub kind: HintKind,
    pub href: Option<String>,
}

#[derive(Deserialize)]
struct RawHint {
    index: usize,
    rect: CssRect,
    kind: String,
    #[serde(default)]
    href: Option<String>,
}

/// Parse the JSON array returned by `resources/hints.js`.
pub fn parse(json: &str) -> Result<Vec<Hint>, String> {
    let raw: Vec<RawHint> =
        serde_json::from_str(json).map_err(|error| format!("invalid hints JSON: {error}"))?;

    raw.into_iter()
        .map(|raw| {
            let kind = match raw.kind.as_str() {
                "link" => HintKind::Link,
                "input" => HintKind::Input,
                "other" => HintKind::Other,
                other => return Err(format!("unknown hint kind: {other}")),
            };
            Ok(Hint {
                index: raw.index,
                rect: raw.rect,
                kind,
                href: raw.href,
            })
        })
        .collect()
}

/// Generate labels for `count` hints from `hint_chars`.
///
/// All labels have the same length (the smallest that fits), so no label is a
/// prefix of another and typing a complete label is unambiguous.
pub fn generate_labels(count: usize, hint_chars: &str) -> Vec<String> {
    let alphabet: Vec<char> = hint_chars.chars().collect();
    let base = alphabet.len();
    if count == 0 || base == 0 {
        return Vec::new();
    }

    let mut length = 1usize;
    while (base as u128)
        .checked_pow(length as u32)
        .unwrap_or(u128::MAX)
        < count as u128
    {
        length += 1;
    }

    (0..count)
        .map(|value| {
            let mut value = value;
            let mut characters = vec![alphabet[0]; length];
            for slot in (0..length).rev() {
                characters[slot] = alphabet[value % base];
                value /= base;
            }
            characters.into_iter().collect()
        })
        .collect()
}

/// Hints plus their labels and the prefix typed so far.
#[derive(Clone, Debug)]
pub struct HintSet {
    pub hints: Vec<Hint>,
    pub labels: Vec<String>,
    pub typed: String,
}

impl HintSet {
    pub fn new(hints: Vec<Hint>, hint_chars: &str) -> Self {
        let labels = generate_labels(hints.len(), hint_chars);
        Self {
            hints,
            labels,
            typed: String::new(),
        }
    }

    /// Indices of hints whose label still matches the typed prefix.
    pub fn matching_indices(&self) -> Vec<usize> {
        self.labels
            .iter()
            .enumerate()
            .filter(|(_, label)| label.starts_with(&self.typed))
            .map(|(index, _)| index)
            .collect()
    }

    pub fn matched_len(&self) -> usize {
        self.typed.chars().count()
    }

    pub fn push_char(&mut self, character: char) {
        self.typed.push(character);
    }

    pub fn backspace(&mut self) {
        self.typed.pop();
    }
}

/// Map a viewport-relative CSS-pixel rect into logical window pixels.
///
/// `origin` is the pane's top-left in logical pixels and `css_to_logical`
/// accounts for hidpi/page zoom (normally 1.0).
pub fn map_rect(rect: CssRect, origin: egui::Pos2, css_to_logical: f32) -> Rect {
    Rect::from_min_size(
        pos2(
            origin.x + rect.x * css_to_logical,
            origin.y + rect.y * css_to_logical,
        ),
        vec2(rect.w * css_to_logical, rect.h * css_to_logical),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(index: usize) -> Hint {
        Hint {
            index,
            rect: CssRect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            kind: HintKind::Other,
            href: None,
        }
    }

    #[test]
    fn labels_are_equal_length_and_unique() {
        for count in [1usize, 6, 9, 10, 80, 81, 82, 200, 1000] {
            let labels = generate_labels(count, "asdfghjkl");
            assert_eq!(labels.len(), count);
            let mut expected_len = 1;
            let mut capacity = 9usize;
            while capacity < count {
                expected_len += 1;
                capacity = capacity.saturating_mul(9);
            }
            assert!(
                labels
                    .iter()
                    .all(|label| label.chars().count() == expected_len)
            );
            let unique: std::collections::HashSet<_> = labels.iter().collect();
            assert_eq!(unique.len(), labels.len());
        }
    }

    #[test]
    fn no_label_is_a_prefix_of_another() {
        let labels = generate_labels(30, "asdfghjkl");
        for first in &labels {
            for second in &labels {
                if first != second {
                    assert!(!second.starts_with(first));
                }
            }
        }
    }

    #[test]
    fn empty_sets_have_no_labels() {
        assert!(generate_labels(0, "asdf").is_empty());
    }

    #[test]
    fn filtering_narrows_by_prefix() {
        let mut set = HintSet::new((0..10).map(hint).collect(), "asdfghjkl");
        assert_eq!(set.matching_indices().len(), 10);
        assert_eq!(set.matched_len(), 0);

        let first = set.labels[3].clone();
        let first_char = first.chars().next().unwrap();
        set.push_char(first_char);
        assert!(!set.matching_indices().is_empty());
        assert_eq!(set.matched_len(), 1);

        let label = set.labels[3].clone();
        set.typed = label.clone();
        assert_eq!(set.matching_indices(), vec![3]);

        set.backspace();
        assert_eq!(set.typed.chars().count(), label.chars().count() - 1);
    }

    #[test]
    fn parses_hint_json() {
        let json = r#"[
            {"index":0,"rect":{"x":10,"y":20,"w":30,"h":40},"kind":"link","href":"https://example.com/"},
            {"index":1,"rect":{"x":1,"y":2,"w":3,"h":4},"kind":"input"}
        ]"#;
        let hints = parse(json).unwrap();
        assert_eq!(hints.len(), 2);
        assert_eq!(hints[0].kind, HintKind::Link);
        assert_eq!(hints[0].href.as_deref(), Some("https://example.com/"));
        assert_eq!(hints[1].kind, HintKind::Input);
        assert_eq!(
            hints[1].rect,
            CssRect {
                x: 1.0,
                y: 2.0,
                w: 3.0,
                h: 4.0
            }
        );
    }

    #[test]
    fn rejects_bad_hint_json() {
        assert!(parse("not json").is_err());
        assert!(parse(r#"[{"index":0,"rect":{"x":0,"y":0,"w":1,"h":1},"kind":"wat"}]"#).is_err());
    }

    #[test]
    fn maps_css_rects_with_offset_and_scale() {
        let rect = CssRect {
            x: 10.0,
            y: 20.0,
            w: 30.0,
            h: 40.0,
        };
        let mapped = map_rect(rect, pos2(100.0, 200.0), 2.0);
        assert_eq!(mapped.min, pos2(120.0, 240.0));
        assert_eq!(mapped.max, pos2(180.0, 320.0));
    }
}
