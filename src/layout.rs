//! Pure layout data model and geometry (spec §6).
//!
//! This module deliberately has no Servo dependencies so it can be unit-tested.
//! M1 only creates single-pane tabs; split/floating operations arrive in M5/M6.

#![allow(dead_code)] // fields/methods for M5–M6 are defined with the data model

use egui::{Rect, pos2};

pub type PaneId = u64;
pub type TabId = u64;

/// Width of the separator between tiled panes, in logical pixels.
const BORDER: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Children side by side (left | right).
    Horizontal,
    /// Children stacked (top / bottom).
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Down,
    Up,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Leaf(PaneId),
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

/// A normalised rectangle: x/y/w/h in 0.0..=1.0 of the content area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FloatingPane {
    pub pane: PaneId,
    pub rect: NormRect,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: TabId,
    /// `None` only when the tab has no tiled panes.
    pub tiled: Option<Node>,
    /// Tab-local floating panes; index order = z-order (last = top).
    pub floating: Vec<FloatingPane>,
    /// The pane with keyboard focus (tiled, tab-floating, or global-floating).
    pub focused: PaneId,
    /// Most-recently-focused panes, for focus fallback.
    pub focus_mru: Vec<PaneId>,
    pub zoomed: Option<PaneId>,
}

impl Tab {
    /// Create a tab with exactly one tiled pane.
    pub fn single(id: TabId, pane: PaneId) -> Self {
        Self {
            id,
            tiled: Some(Node::Leaf(pane)),
            floating: Vec::new(),
            focused: pane,
            focus_mru: vec![pane],
            zoomed: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Tiled,
    TabFloating,
    GlobalFloating,
}

/// Pure layout computation (spec §6): each visible pane's rect in logical px,
/// in draw order (tiled, then tab floats, then global floats).
pub fn compute_layout(
    tab: &Tab,
    global_floating: &[FloatingPane],
    floating_visible: bool,
    content: Rect,
) -> Vec<(PaneId, Rect, Layer)> {
    let mut panes = Vec::new();

    if let Some(zoomed) = tab.zoomed {
        if contains_pane(tab.tiled.as_ref(), zoomed) {
            panes.push((zoomed, content, Layer::Tiled));
        }
    } else if let Some(node) = &tab.tiled {
        layout_node(node, content, &mut panes);
    }

    if floating_visible {
        for floating in &tab.floating {
            panes.push((
                floating.pane,
                norm_rect_to_rect(floating.rect, content),
                Layer::TabFloating,
            ));
        }
        for floating in global_floating {
            panes.push((
                floating.pane,
                norm_rect_to_rect(floating.rect, content),
                Layer::GlobalFloating,
            ));
        }
    }

    panes
}

/// Map a normalised floating rect into logical window pixels.
pub fn norm_rect_to_rect(norm: NormRect, content: Rect) -> Rect {
    Rect::from_min_size(
        pos2(
            content.min.x + norm.x * content.width(),
            content.min.y + norm.y * content.height(),
        ),
        egui::vec2(norm.w * content.width(), norm.h * content.height()),
    )
}

/// Minimum floating size as a fraction of the content area.
pub fn min_norm_size(content: Rect, min: (f32, f32)) -> (f32, f32) {
    let width = content.width().max(1.0);
    let height = content.height().max(1.0);
    ((min.0 / width).min(1.0), (min.1 / height).min(1.0))
}

/// Default floating rect: 60% × 60%, centered, at least `min_pane_size`.
pub fn centered_norm_rect(content: Rect, min: (f32, f32)) -> NormRect {
    let (min_w, min_h) = min_norm_size(content, min);
    let w = 0.6f32.max(min_w).min(1.0);
    let h = 0.6f32.max(min_h).min(1.0);
    NormRect {
        x: (1.0 - w) / 2.0,
        y: (1.0 - h) / 2.0,
        w,
        h,
    }
}

/// Keep a floating pane fully inside the content area.
pub fn clamp_float_position(norm: &mut NormRect) {
    norm.x = norm.x.clamp(0.0, (1.0 - norm.w).max(0.0));
    norm.y = norm.y.clamp(0.0, (1.0 - norm.h).max(0.0));
}

/// Clamp a floating pane's size to the minimum pane size and content bounds,
/// then repair its position.
pub fn clamp_float_size(norm: &mut NormRect, content: Rect, min: (f32, f32)) {
    let (min_w, min_h) = min_norm_size(content, min);
    let max_w = (1.0 - norm.x).max(min_w);
    let max_h = (1.0 - norm.y).max(min_h);
    norm.w = norm.w.clamp(min_w.min(max_w), max_w);
    norm.h = norm.h.clamp(min_h.min(max_h), max_h);
    clamp_float_position(norm);
}

fn layout_node(node: &Node, rect: Rect, out: &mut Vec<(PaneId, Rect, Layer)>) {
    match node {
        Node::Leaf(pane) => out.push((*pane, rect, Layer::Tiled)),
        Node::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (first_rect, second_rect) = split_child_rects(rect, *axis, *ratio);
            layout_node(first, first_rect, out);
            layout_node(second, second_rect, out);
        }
    }
}

/// Rectangles of a split's two children (spec §6).
pub fn split_child_rects(rect: Rect, axis: Axis, ratio: f32) -> (Rect, Rect) {
    let ratio = ratio.clamp(0.1, 0.9);
    match axis {
        Axis::Horizontal => {
            let usable = (rect.width() - BORDER).max(0.0);
            let first_width = usable * ratio;
            (
                Rect::from_min_max(rect.min, pos2(rect.min.x + first_width, rect.max.y)),
                Rect::from_min_max(
                    pos2(rect.min.x + first_width + BORDER, rect.min.y),
                    rect.max,
                ),
            )
        }
        Axis::Vertical => {
            let usable = (rect.height() - BORDER).max(0.0);
            let first_height = usable * ratio;
            (
                Rect::from_min_max(rect.min, pos2(rect.max.x, rect.min.y + first_height)),
                Rect::from_min_max(
                    pos2(rect.min.x, rect.min.y + first_height + BORDER),
                    rect.max,
                ),
            )
        }
    }
}

/// Whether splitting `rect` along `axis` respects `min_pane_size`.
pub fn can_split(rect: Rect, axis: Axis, min: (f32, f32)) -> bool {
    match axis {
        Axis::Horizontal => {
            let half = (rect.width() - BORDER).max(0.0) / 2.0;
            half >= min.0 && rect.height() >= min.1
        }
        Axis::Vertical => {
            let half = (rect.height() - BORDER).max(0.0) / 2.0;
            half >= min.1 && rect.width() >= min.0
        }
    }
}

/// Replace `target`'s leaf with a 0.5 split; the target stays first.
pub fn split_leaf(tiled: &mut Option<Node>, target: PaneId, axis: Axis, new_pane: PaneId) -> bool {
    let Some(root) = tiled.take() else {
        return false;
    };
    match replace_leaf(root, target, axis, new_pane) {
        Ok(node) => {
            *tiled = Some(node);
            true
        }
        Err(old) => {
            *tiled = Some(old);
            false
        }
    }
}

fn replace_leaf(node: Node, target: PaneId, axis: Axis, new_pane: PaneId) -> Result<Node, Node> {
    match node {
        Node::Leaf(pane) if pane == target => Ok(Node::Split {
            axis,
            ratio: 0.5,
            first: Box::new(Node::Leaf(pane)),
            second: Box::new(Node::Leaf(new_pane)),
        }),
        Node::Leaf(pane) => Err(Node::Leaf(pane)),
        Node::Split {
            axis: split_axis,
            ratio,
            first,
            second,
        } => match replace_leaf(*first, target, axis, new_pane) {
            Ok(new_first) => Ok(Node::Split {
                axis: split_axis,
                ratio,
                first: Box::new(new_first),
                second,
            }),
            Err(old_first) => match replace_leaf(*second, target, axis, new_pane) {
                Ok(new_second) => Ok(Node::Split {
                    axis: split_axis,
                    ratio,
                    first: Box::new(old_first),
                    second: Box::new(new_second),
                }),
                Err(old_second) => Err(Node::Split {
                    axis: split_axis,
                    ratio,
                    first: Box::new(old_first),
                    second: Box::new(old_second),
                }),
            },
        },
    }
}

/// Remove a leaf; its sibling replaces the parent split (spec §7.6).
pub fn remove_pane(tiled: &mut Option<Node>, pane: PaneId) -> bool {
    let Some(root) = tiled.take() else {
        return false;
    };
    match remove_node(root, pane) {
        (true, replacement) => {
            *tiled = replacement;
            true
        }
        (false, old) => {
            *tiled = old;
            false
        }
    }
}

fn remove_node(node: Node, pane: PaneId) -> (bool, Option<Node>) {
    match node {
        Node::Leaf(id) if id == pane => (true, None),
        Node::Leaf(id) => (false, Some(Node::Leaf(id))),
        Node::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (found, new_first) = remove_node(*first, pane);
            if found {
                return match new_first {
                    Some(new_first) => (
                        true,
                        Some(Node::Split {
                            axis,
                            ratio,
                            first: Box::new(new_first),
                            second,
                        }),
                    ),
                    None => (true, Some(*second)),
                };
            }
            let old_first = new_first.expect("subtree without the pane is unchanged");

            let (found, new_second) = remove_node(*second, pane);
            if found {
                return match new_second {
                    Some(new_second) => (
                        true,
                        Some(Node::Split {
                            axis,
                            ratio,
                            first: Box::new(old_first),
                            second: Box::new(new_second),
                        }),
                    ),
                    None => (true, Some(old_first)),
                };
            }
            let old_second = new_second.expect("subtree without the pane is unchanged");

            (
                false,
                Some(Node::Split {
                    axis,
                    ratio,
                    first: Box::new(old_first),
                    second: Box::new(old_second),
                }),
            )
        }
    }
}

fn overlap_x(a: Rect, b: Rect) -> f32 {
    (a.max.x.min(b.max.x) - a.min.x.max(b.min.x)).max(0.0)
}

fn overlap_y(a: Rect, b: Rect) -> f32 {
    (a.max.y.min(b.max.y) - a.min.y.max(b.min.y)).max(0.0)
}

/// Pick the tiled pane adjacent in `direction` with the largest perpendicular
/// overlap. Ties prefer the most-recently focused pane, then top/left-most.
pub fn directional_focus(
    layout: &[(PaneId, Rect, Layer)],
    focused: PaneId,
    direction: Direction,
    mru: &[PaneId],
) -> Option<PaneId> {
    let (focused_rect, focused_layer) = layout
        .iter()
        .find(|(pane, _, _)| *pane == focused)
        .map(|(_, rect, layer)| (*rect, *layer))?;

    let mut best: Option<(PaneId, f32, usize, f32)> = None;
    for (pane, rect, layer) in layout {
        let same_layer = match focused_layer {
            Layer::Tiled => *layer == Layer::Tiled,
            Layer::TabFloating | Layer::GlobalFloating => *layer != Layer::Tiled,
        };
        if !same_layer || *pane == focused {
            continue;
        }
        let (adjacent, overlap) = match direction {
            Direction::Left => (
                rect.max.x <= focused_rect.min.x + 0.5,
                overlap_y(*rect, focused_rect),
            ),
            Direction::Right => (
                rect.min.x >= focused_rect.max.x - 0.5,
                overlap_y(*rect, focused_rect),
            ),
            Direction::Up => (
                rect.max.y <= focused_rect.min.y + 0.5,
                overlap_x(*rect, focused_rect),
            ),
            Direction::Down => (
                rect.min.y >= focused_rect.max.y - 0.5,
                overlap_x(*rect, focused_rect),
            ),
        };
        if !adjacent || overlap <= 0.0 {
            continue;
        }

        let rank = mru.iter().position(|id| id == pane).unwrap_or(usize::MAX);
        let edge = match direction {
            Direction::Left | Direction::Right => rect.min.y,
            Direction::Up | Direction::Down => rect.min.x,
        };
        let better = match best {
            None => true,
            Some((_, best_overlap, best_rank, best_edge)) => {
                overlap > best_overlap + 0.01
                    || ((overlap - best_overlap).abs() <= 0.01
                        && (rank < best_rank || (rank == best_rank && edge < best_edge)))
            }
        };
        if better {
            best = Some((*pane, overlap, rank, edge));
        }
    }

    best.map(|(pane, _, _, _)| pane)
}

/// Move the nearest matching-axis ancestor's border (spec §7.2 Resize mode).
pub fn resize_focused(
    node: &mut Node,
    content: Rect,
    focused: PaneId,
    direction: Direction,
    step: f32,
    min: (f32, f32),
) -> bool {
    let axis = match direction {
        Direction::Left | Direction::Right => Axis::Horizontal,
        Direction::Down | Direction::Up => Axis::Vertical,
    };
    let delta = match direction {
        Direction::Left | Direction::Up => -step,
        Direction::Right | Direction::Down => step,
    };
    resize_node(node, content, focused, axis, delta, min).unwrap_or(false)
}

fn resize_node(
    node: &mut Node,
    rect: Rect,
    focused: PaneId,
    axis: Axis,
    delta: f32,
    min: (f32, f32),
) -> Option<bool> {
    match node {
        Node::Leaf(pane) => {
            if *pane == focused {
                Some(false)
            } else {
                None
            }
        }
        Node::Split {
            axis: split_axis,
            ratio,
            first,
            second,
        } => {
            let in_first = contains_pane(Some(first.as_ref()), focused);
            let in_second = !in_first && contains_pane(Some(second.as_ref()), focused);
            if !in_first && !in_second {
                return None;
            }

            let (first_rect, second_rect) = split_child_rects(rect, *split_axis, *ratio);
            let deeper = if in_first {
                resize_node(first.as_mut(), first_rect, focused, axis, delta, min)
            } else {
                resize_node(second.as_mut(), second_rect, focused, axis, delta, min)
            };

            match deeper {
                Some(true) => Some(true),
                None => Some(false),
                Some(false) => {
                    if *split_axis != axis {
                        return Some(false);
                    }
                    let usable = match split_axis {
                        Axis::Horizontal => rect.width() - BORDER,
                        Axis::Vertical => rect.height() - BORDER,
                    };
                    if usable <= 0.0 {
                        return Some(false);
                    }
                    let min_extent = match split_axis {
                        Axis::Horizontal => min.0,
                        Axis::Vertical => min.1,
                    };
                    let min_fraction = min_extent / usable;
                    let low = 0.1f32.max(min_fraction);
                    let high = 0.9f32.min(1.0 - min_fraction);
                    if low > high {
                        return Some(false);
                    }
                    *ratio = (*ratio + delta).clamp(low, high);
                    Some(true)
                }
            }
        }
    }
}

pub fn contains_pane(node: Option<&Node>, pane: PaneId) -> bool {
    match node {
        None => false,
        Some(Node::Leaf(id)) => *id == pane,
        Some(Node::Split { first, second, .. }) => {
            contains_pane(Some(first), pane) || contains_pane(Some(second), pane)
        }
    }
}

/// Collect all pane ids in a tiled tree (pre-order).
pub fn tiled_pane_ids(node: Option<&Node>) -> Vec<PaneId> {
    let mut ids = Vec::new();
    fn walk(node: &Node, ids: &mut Vec<PaneId>) {
        match node {
            Node::Leaf(pane) => ids.push(*pane),
            Node::Split { first, second, .. } => {
                walk(first, ids);
                walk(second, ids);
            }
        }
    }
    if let Some(node) = node {
        walk(node, &mut ids);
    }
    ids
}

/// Physical size of a rect, clamped to at least 1×1.
pub fn physical_size(rect: Rect, scale_factor: f64) -> winit::dpi::PhysicalSize<u32> {
    winit::dpi::PhysicalSize::new(
        (rect.width() as f64 * scale_factor).round().max(1.0) as u32,
        (rect.height() as f64 * scale_factor).round().max(1.0) as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;

    fn content() -> Rect {
        Rect::from_min_size(pos2(0.0, 24.0), vec2(1000.0, 600.0))
    }

    #[test]
    fn single_leaf_fills_content() {
        let tab = Tab::single(1, 10);
        let layout = compute_layout(&tab, &[], true, content());
        assert_eq!(layout, vec![(10, content(), Layer::Tiled)]);
    }

    #[test]
    fn horizontal_split_reserves_a_border() {
        let tab = Tab {
            tiled: Some(Node::Split {
                axis: Axis::Horizontal,
                ratio: 0.5,
                first: Box::new(Node::Leaf(1)),
                second: Box::new(Node::Leaf(2)),
            }),
            ..Tab::single(1, 1)
        };
        let layout = compute_layout(&tab, &[], true, content());
        assert_eq!(layout.len(), 2);
        let (first_id, first_rect, _) = layout[0];
        let (second_id, second_rect, _) = layout[1];
        assert_eq!((first_id, second_id), (1, 2));
        assert!((first_rect.width() - (content().width() - BORDER) / 2.0).abs() < 0.01);
        assert_eq!(first_rect.max.x + BORDER, second_rect.min.x);
        assert_eq!(second_rect.max, content().max);
    }

    #[test]
    fn zoom_shows_only_the_zoomed_pane() {
        let mut tab = Tab::single(1, 10);
        tab.zoomed = Some(10);
        assert_eq!(
            compute_layout(&tab, &[], true, content()),
            vec![(10, content(), Layer::Tiled)]
        );
    }

    #[test]
    fn zoom_in_a_split_expands_the_focused_pane_to_full_content() {
        let mut tab = Tab {
            tiled: Some(Node::Split {
                axis: Axis::Horizontal,
                ratio: 0.5,
                first: Box::new(Node::Leaf(1)),
                second: Box::new(Node::Leaf(2)),
            }),
            ..Tab::single(1, 1)
        };
        tab.focused = 2;
        tab.zoomed = Some(2);
        assert_eq!(
            compute_layout(&tab, &[], true, content()),
            vec![(2, content(), Layer::Tiled)]
        );
    }

    #[test]
    fn tiled_pane_ids_walk_the_tree() {
        let node = Node::Split {
            axis: Axis::Vertical,
            ratio: 0.5,
            first: Box::new(Node::Leaf(1)),
            second: Box::new(Node::Split {
                axis: Axis::Horizontal,
                ratio: 0.5,
                first: Box::new(Node::Leaf(2)),
                second: Box::new(Node::Leaf(3)),
            }),
        };
        assert_eq!(tiled_pane_ids(Some(&node)), vec![1, 2, 3]);
    }

    fn grid_layout() -> Vec<(PaneId, Rect, Layer)> {
        // 2x2 grid: 1 3 / 2 4
        let node = Node::Split {
            axis: Axis::Horizontal,
            ratio: 0.5,
            first: Box::new(Node::Split {
                axis: Axis::Vertical,
                ratio: 0.5,
                first: Box::new(Node::Leaf(1)),
                second: Box::new(Node::Leaf(2)),
            }),
            second: Box::new(Node::Split {
                axis: Axis::Vertical,
                ratio: 0.5,
                first: Box::new(Node::Leaf(3)),
                second: Box::new(Node::Leaf(4)),
            }),
        };
        compute_layout(
            &Tab {
                tiled: Some(node),
                ..Tab::single(1, 1)
            },
            &[],
            true,
            content(),
        )
    }

    #[test]
    fn split_leaf_replaces_target() {
        let mut tiled = Some(Node::Leaf(1));
        assert!(split_leaf(&mut tiled, 1, Axis::Horizontal, 2));
        assert_eq!(
            tiled,
            Some(Node::Split {
                axis: Axis::Horizontal,
                ratio: 0.5,
                first: Box::new(Node::Leaf(1)),
                second: Box::new(Node::Leaf(2)),
            })
        );
        assert!(!split_leaf(&mut tiled, 9, Axis::Vertical, 3));
    }

    #[test]
    fn remove_pane_collapses_and_empties() {
        let mut tiled = Some(Node::Split {
            axis: Axis::Horizontal,
            ratio: 0.4,
            first: Box::new(Node::Leaf(1)),
            second: Box::new(Node::Leaf(2)),
        });
        assert!(remove_pane(&mut tiled, 2));
        assert_eq!(tiled, Some(Node::Leaf(1)));
        assert!(remove_pane(&mut tiled, 1));
        assert!(tiled.is_none());
        assert!(!remove_pane(&mut tiled, 1));
    }

    #[test]
    fn directional_focus_picks_adjacent_panes() {
        let layout = grid_layout();
        assert_eq!(
            directional_focus(&layout, 1, Direction::Right, &[1, 2, 3, 4]),
            Some(3)
        );
        assert_eq!(
            directional_focus(&layout, 1, Direction::Down, &[1, 2, 3, 4]),
            Some(2)
        );
        assert_eq!(
            directional_focus(&layout, 4, Direction::Right, &[1, 2, 3, 4]),
            None
        );
        assert_eq!(
            directional_focus(&layout, 4, Direction::Down, &[1, 2, 3, 4]),
            None
        );
    }

    #[test]
    fn directional_focus_ties_use_mru_then_edge() {
        let node = Node::Split {
            axis: Axis::Horizontal,
            ratio: 0.5,
            first: Box::new(Node::Leaf(1)),
            second: Box::new(Node::Split {
                axis: Axis::Vertical,
                ratio: 0.5,
                first: Box::new(Node::Leaf(2)),
                second: Box::new(Node::Leaf(3)),
            }),
        };
        let layout = compute_layout(
            &Tab {
                tiled: Some(node),
                ..Tab::single(1, 1)
            },
            &[],
            true,
            content(),
        );
        // Pane 1 spans the full height; 2 and 3 have equal overlap.
        assert_eq!(
            directional_focus(&layout, 1, Direction::Right, &[1, 2, 3]),
            Some(2)
        );
        assert_eq!(
            directional_focus(&layout, 1, Direction::Right, &[1, 3, 2]),
            Some(3)
        );
    }

    #[test]
    fn can_split_respects_min_size() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(1000.0, 600.0));
        assert!(can_split(rect, Axis::Horizontal, (200.0, 100.0)));
        assert!(can_split(rect, Axis::Vertical, (200.0, 100.0)));

        let narrow = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(300.0, 600.0));
        assert!(!can_split(narrow, Axis::Horizontal, (200.0, 100.0)));
        assert!(can_split(narrow, Axis::Vertical, (200.0, 100.0)));

        let short = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(1000.0, 150.0));
        assert!(can_split(short, Axis::Horizontal, (200.0, 100.0)));
        assert!(!can_split(short, Axis::Vertical, (200.0, 100.0)));
    }

    #[test]
    fn resize_moves_nearest_matching_ancestor() {
        let content = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(1000.0, 600.0));
        let mut node = Node::Split {
            axis: Axis::Vertical,
            ratio: 0.5,
            first: Box::new(Node::Split {
                axis: Axis::Horizontal,
                ratio: 0.5,
                first: Box::new(Node::Leaf(1)),
                second: Box::new(Node::Leaf(2)),
            }),
            second: Box::new(Node::Leaf(3)),
        };

        // Right inside the inner horizontal split adjusts the inner ratio.
        assert!(resize_focused(
            &mut node,
            content,
            2,
            Direction::Right,
            0.05,
            (200.0, 100.0)
        ));
        match &node {
            Node::Split { ratio, first, .. } => {
                assert!((*ratio - 0.5).abs() < 0.001);
                match first.as_ref() {
                    Node::Split { ratio, .. } => assert!((*ratio - 0.55).abs() < 0.001),
                    _ => panic!("expected inner split"),
                }
            }
            _ => panic!("expected root split"),
        }

        // Down from pane 2 adjusts the outer vertical split.
        assert!(resize_focused(
            &mut node,
            content,
            2,
            Direction::Down,
            0.05,
            (200.0, 100.0)
        ));
        match &node {
            Node::Split { ratio, .. } => assert!((*ratio - 0.55).abs() < 0.001),
            _ => panic!(),
        }
    }

    #[test]
    fn resize_clamps_to_min_size_and_axis() {
        let content = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(1000.0, 600.0));
        let mut node = Node::Split {
            axis: Axis::Vertical,
            ratio: 0.2,
            first: Box::new(Node::Leaf(1)),
            second: Box::new(Node::Leaf(2)),
        };
        assert!(resize_focused(
            &mut node,
            content,
            1,
            Direction::Up,
            0.1,
            (200.0, 100.0)
        ));
        match &node {
            Node::Split { ratio, .. } => {
                assert!(*ratio >= 0.1);
                assert!(*ratio > 0.16); // min-height bound at ~100/599
            }
            _ => panic!(),
        }

        // No vertical ancestor: a purely horizontal tree ignores Down.
        let mut horizontal = Node::Split {
            axis: Axis::Horizontal,
            ratio: 0.5,
            first: Box::new(Node::Leaf(1)),
            second: Box::new(Node::Leaf(2)),
        };
        assert!(!resize_focused(
            &mut horizontal,
            content,
            1,
            Direction::Down,
            0.05,
            (200.0, 100.0)
        ));
    }

    #[test]
    fn floats_draw_above_tiled_in_z_order() {
        let mut tab = Tab::single(1, 1);
        tab.floating.push(FloatingPane {
            pane: 2,
            rect: NormRect {
                x: 0.25,
                y: 0.5,
                w: 0.5,
                h: 0.5,
            },
        });
        let global = vec![FloatingPane {
            pane: 3,
            rect: NormRect {
                x: 0.1,
                y: 0.1,
                w: 0.2,
                h: 0.2,
            },
        }];
        let layout = compute_layout(&tab, &global, true, content());
        assert_eq!(
            layout.iter().map(|(pane, _, _)| *pane).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(layout[0].2, Layer::Tiled);
        assert_eq!(layout[1].2, Layer::TabFloating);
        assert_eq!(layout[2].2, Layer::GlobalFloating);
        assert_eq!(
            layout[1].1,
            Rect::from_min_size(pos2(250.0, 324.0), egui::vec2(500.0, 300.0))
        );

        // Hidden floating layer.
        assert_eq!(compute_layout(&tab, &global, false, content()).len(), 1);
    }

    #[test]
    fn directional_focus_stays_within_the_floating_layer() {
        let mut tab = Tab::single(1, 1);
        tab.floating.push(FloatingPane {
            pane: 2,
            rect: NormRect {
                x: 0.0,
                y: 0.3,
                w: 0.4,
                h: 0.4,
            },
        });
        let global = vec![FloatingPane {
            pane: 3,
            rect: NormRect {
                x: 0.6,
                y: 0.3,
                w: 0.4,
                h: 0.4,
            },
        }];
        let layout = compute_layout(&tab, &global, true, content());
        assert_eq!(
            directional_focus(&layout, 2, Direction::Right, &[2, 3]),
            Some(3)
        );
        // Tiled focus only considers tiled panes.
        assert_eq!(directional_focus(&layout, 1, Direction::Right, &[1]), None);
    }

    #[test]
    fn centered_float_clamps_to_min_size_and_content() {
        let small = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(300.0, 150.0));
        let norm = centered_norm_rect(small, (200.0, 100.0));
        assert!(norm.w * 300.0 >= 199.9);
        assert!(norm.h * 150.0 >= 99.9);
        assert!(norm.x >= 0.0 && norm.y >= 0.0);
        assert!(norm.x + norm.w <= 1.0001);
        assert!(norm.y + norm.h <= 1.0001);

        let mut position = NormRect {
            x: 0.9,
            y: 0.9,
            w: 0.5,
            h: 0.5,
        };
        clamp_float_position(&mut position);
        assert!((position.x - 0.5).abs() < 1e-6);
        assert!((position.y - 0.5).abs() < 1e-6);

        let mut size = NormRect {
            x: 0.8,
            y: 0.8,
            w: 0.01,
            h: 0.01,
        };
        clamp_float_size(&mut size, content(), (200.0, 100.0));
        assert!(size.w * content().width() >= 199.9);
        assert!(size.h * content().height() >= 99.9);
        assert!(size.x + size.w <= 1.0001);
        assert!(size.y + size.h <= 1.0001);
    }

    #[test]
    fn physical_size_never_zero() {
        let size = physical_size(Rect::from_min_size(pos2(0.0, 0.0), egui::Vec2::ZERO), 1.0);
        assert_eq!((size.width, size.height), (1, 1));
    }
}
