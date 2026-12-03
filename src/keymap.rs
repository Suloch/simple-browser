//! Modal key handling (spec §7.1–§7.3).
//!
//! Pure module: no Servo or winit dependencies. The state machine owns the
//! mode, pending sequence, command line and help overlay. Timing (1 s sequence
//! timeout, 2 s prefix timeout) is driven by `app.rs`, which inspects the state
//! after each key.

use crate::commands::{Action, PromptPrefill, SplitAxis};
use crate::layout::{Axis, Direction};

#[allow(dead_code)] // Resize/Move arrive in M5/M6
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Hint,
    Prefix,
    Resize,
    Move,
    Command,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Hint => "HINT",
            Mode::Prefix => "PREFIX",
            Mode::Resize => "RESIZE",
            Mode::Move => "MOVE",
            Mode::Command => "COMMAND",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpKind {
    /// `?`: page-navigation bindings.
    Normal,
    /// `` `? ``: window-management bindings.
    Prefix,
}

/// The subset of a key event the pure keymap understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Enter,
    Esc,
    Backspace,
    Left,
    Right,
    Up,
    Down,
    CtrlU,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Action(Action),
    /// Forward the original input event to the page.
    Forward,
    Consumed,
}

#[derive(Clone, Copy, Debug)]
pub struct HandleOptions {
    pub prefix: char,
    /// Whether the focused host is a passthrough site (spec §7.1).
    pub passthrough: bool,
}

/// Editable command line with a byte cursor that stays on char boundaries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandLine {
    pub text: String,
    pub cursor: usize,
}

impl CommandLine {
    pub fn with_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self { text, cursor }
    }

    pub fn insert(&mut self, character: char) {
        self.text.insert(self.cursor, character);
        self.cursor += character.len_utf8();
    }

    pub fn backspace(&mut self) {
        let Some((index, _)) = self.text[..self.cursor].char_indices().next_back() else {
            return;
        };
        self.text.remove(index);
        self.cursor = index;
    }

    pub fn left(&mut self) {
        if let Some((index, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.cursor = index;
        }
    }

    pub fn right(&mut self) {
        if let Some(character) = self.text[self.cursor..].chars().next() {
            self.cursor += character.len_utf8();
        }
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }
}

/// Mutable modal input state owned by the app.
#[derive(Clone, Debug)]
pub struct InputState {
    pub mode: Mode,
    pub pending: Vec<Key>,
    pub command: Option<CommandLine>,
    pub prefix_previous: Mode,
    pub help: Option<HelpKind>,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            mode: Mode::Normal,
            pending: Vec::new(),
            command: None,
            prefix_previous: Mode::Normal,
            help: None,
        }
    }
}

impl InputState {
    /// Reset to Normal and drop any pending sequence, prompt or help overlay.
    pub fn reset(&mut self) {
        self.mode = Mode::Normal;
        self.pending.clear();
        self.command = None;
        self.help = None;
    }
}

pub fn handle(key: Key, state: &mut InputState, options: HandleOptions) -> Outcome {
    // The help overlay is modal: only ? and Esc dismiss it.
    if state.help.is_some() {
        if key == Key::Esc || key == Key::Char('?') {
            state.help = None;
        }
        return Outcome::Consumed;
    }

    match state.mode {
        Mode::Normal => handle_normal(key, state, options),
        Mode::Insert => handle_insert(key, state, options),
        Mode::Prefix => handle_prefix(key, state, options),
        Mode::Command => handle_command(key, state),
        Mode::Resize => handle_resize(key, state),
        Mode::Move => handle_move(key, state),
        Mode::Hint => Outcome::Consumed,
    }
}

fn handle_normal(key: Key, state: &mut InputState, options: HandleOptions) -> Outcome {
    // Multi-key sequences: `gg`, `gi`, `go`, `;t`, `;T`.
    if !state.pending.is_empty() {
        let pending = std::mem::take(&mut state.pending);
        // Esc cancels the sequence and is still forwarded to the page.
        if key == Key::Esc {
            return Outcome::Forward;
        }
        return match (pending.as_slice(), key) {
            ([Key::Char('g')], Key::Char('g')) => Outcome::Action(Action::ScrollToTop),
            ([Key::Char('g')], Key::Char('i')) => Outcome::Action(Action::FocusFirstEditable),
            ([Key::Char('g')], Key::Char('o')) => {
                Outcome::Action(Action::OpenPrompt(PromptPrefill::OpenCurrent))
            }
            ([Key::Char(';')], Key::Char('t')) => {
                Outcome::Action(Action::HintNewTab { background: false })
            }
            ([Key::Char(';')], Key::Char('T')) => {
                Outcome::Action(Action::HintNewTab { background: true })
            }
            ([Key::Char(';')], Key::Char('v')) => Outcome::Action(Action::HintSplit {
                axis: SplitAxis::Horizontal,
            }),
            ([Key::Char(';')], Key::Char('s')) => Outcome::Action(Action::HintSplit {
                axis: SplitAxis::Vertical,
            }),
            ([Key::Char(';')], Key::Char('w')) => {
                Outcome::Action(Action::HintFloat { global: false })
            }
            ([Key::Char(';')], Key::Char('g')) => {
                Outcome::Action(Action::HintFloat { global: true })
            }
            _ => Outcome::Consumed,
        };
    }

    if key == Key::Char(options.prefix) {
        state.prefix_previous = Mode::Normal;
        state.mode = Mode::Prefix;
        return Outcome::Consumed;
    }

    match key {
        Key::Char('j') => Outcome::Action(Action::ScrollDown),
        Key::Char('k') => Outcome::Action(Action::ScrollUp),
        Key::Char('h') => Outcome::Action(Action::ScrollLeft),
        Key::Char('l') => Outcome::Action(Action::ScrollRight),
        Key::Char('d') => Outcome::Action(Action::HalfPageDown),
        Key::Char('u') => Outcome::Action(Action::HalfPageUp),
        Key::Char('G') => Outcome::Action(Action::ScrollToBottom),
        Key::Char('H') => Outcome::Action(Action::HistoryBack),
        Key::Char('L') => Outcome::Action(Action::HistoryForward),
        Key::Char('r') => Outcome::Action(Action::Reload),
        Key::Char('f') => Outcome::Action(Action::FollowHints),
        Key::Char('F') => Outcome::Action(Action::HintSplit {
            axis: SplitAxis::Auto,
        }),
        Key::Char('g') => {
            state.pending.push(Key::Char('g'));
            Outcome::Consumed
        }
        Key::Char(';') => {
            state.pending.push(Key::Char(';'));
            Outcome::Consumed
        }
        Key::Char('i') => {
            state.mode = Mode::Insert;
            Outcome::Consumed
        }
        Key::Char('o') => Outcome::Action(Action::OpenPrompt(PromptPrefill::Open)),
        Key::Char('O') => Outcome::Action(Action::OpenPrompt(PromptPrefill::TabOpen)),
        Key::Char(':') => Outcome::Action(Action::OpenPrompt(PromptPrefill::Empty)),
        Key::Char('?') => {
            state.help = Some(HelpKind::Normal);
            Outcome::Consumed
        }
        // Esc always reaches the page (closes page modals).
        Key::Esc => {
            state.pending.clear();
            Outcome::Forward
        }
        Key::Enter
        | Key::Backspace
        | Key::Left
        | Key::Right
        | Key::Up
        | Key::Down
        | Key::CtrlU
        | Key::Other => forward_or_swallow(options),
        Key::Char(_) => forward_or_swallow(options),
    }
}

fn handle_insert(key: Key, state: &mut InputState, options: HandleOptions) -> Outcome {
    if key == Key::Char(options.prefix) {
        state.prefix_previous = Mode::Insert;
        state.mode = Mode::Prefix;
        Outcome::Consumed
    } else if key == Key::Esc {
        state.mode = Mode::Normal;
        state.pending.clear();
        Outcome::Action(Action::BlurActiveElement)
    } else {
        Outcome::Forward
    }
}

fn handle_prefix(key: Key, state: &mut InputState, options: HandleOptions) -> Outcome {
    match key {
        Key::Esc => {
            state.mode = state.prefix_previous;
            Outcome::Consumed
        }
        Key::Char('?') => {
            state.help = Some(HelpKind::Prefix);
            state.mode = Mode::Normal;
            Outcome::Consumed
        }
        // Prefix twice sends a literal backtick to the page.
        Key::Char(character) if character == options.prefix => {
            state.mode = state.prefix_previous;
            Outcome::Forward
        }
        // Tab commands (pulled forward from M4).
        Key::Char('c') => prefix_action(state, Action::NewTab),
        Key::Char('n') => prefix_action(state, Action::NextTab),
        Key::Char('p') => prefix_action(state, Action::PrevTab),
        Key::Char(digit @ '0'..='9') => {
            prefix_action(state, Action::GoToTab((digit as u8 - b'0') as usize))
        }
        Key::Char('&') => prefix_action(state, Action::CloseTab),
        // Tiled pane commands (M5).
        Key::Char('%') => prefix_action(
            state,
            Action::SplitPane {
                axis: Axis::Horizontal,
            },
        ),
        Key::Char('"') => prefix_action(
            state,
            Action::SplitPane {
                axis: Axis::Vertical,
            },
        ),
        Key::Char('h') | Key::Left => prefix_action(state, Action::FocusDirection(Direction::Left)),
        Key::Char('j') | Key::Down => prefix_action(state, Action::FocusDirection(Direction::Down)),
        Key::Char('k') | Key::Up => prefix_action(state, Action::FocusDirection(Direction::Up)),
        Key::Char('l') | Key::Right => {
            prefix_action(state, Action::FocusDirection(Direction::Right))
        }
        Key::Char('o') => prefix_action(state, Action::FocusNextPane),
        Key::Char('x') => prefix_action(state, Action::ClosePane),
        Key::Char('z') => prefix_action(state, Action::ToggleZoom),
        Key::Char('r') => prefix_action(state, Action::EnterResizeMode),
        // Floating panes (M6).
        Key::Char('f') => prefix_action(state, Action::NewTabFloat),
        Key::Char('g') => prefix_action(state, Action::NewGlobalFloat),
        Key::Char('F') => prefix_action(state, Action::ToggleFloat),
        Key::Char('G') => prefix_action(state, Action::ToggleFloatScope),
        Key::Char('W') => prefix_action(state, Action::ToggleFloatingVisible),
        Key::Char('m') => prefix_action(state, Action::EnterMoveMode),
        // A key not handled here returns to the previous mode, matching tmux.
        _ => {
            state.mode = state.prefix_previous;
            Outcome::Consumed
        }
    }
}

fn prefix_action(state: &mut InputState, action: Action) -> Outcome {
    state.mode = state.prefix_previous;
    Outcome::Action(action)
}

fn handle_command(key: Key, state: &mut InputState) -> Outcome {
    let Some(command) = state.command.as_mut() else {
        state.mode = Mode::Normal;
        return Outcome::Consumed;
    };

    match key {
        Key::Char(character) => {
            command.insert(character);
            Outcome::Consumed
        }
        Key::Backspace => {
            command.backspace();
            Outcome::Consumed
        }
        Key::Left => {
            command.left();
            Outcome::Consumed
        }
        Key::Right => {
            command.right();
            Outcome::Consumed
        }
        Key::CtrlU => {
            command.clear();
            Outcome::Consumed
        }
        Key::Enter => {
            let text = command.text.clone();
            state.command = None;
            state.mode = Mode::Normal;
            Outcome::Action(Action::SubmitPrompt(text))
        }
        Key::Esc => {
            state.command = None;
            state.mode = Mode::Normal;
            Outcome::Action(Action::CancelPrompt)
        }
        Key::Up | Key::Down | Key::Other => Outcome::Consumed,
    }
}

fn handle_resize(key: Key, state: &mut InputState) -> Outcome {
    match key {
        Key::Esc | Key::Enter => {
            state.mode = Mode::Normal;
            Outcome::Consumed
        }
        Key::Char('h') => Outcome::Action(Action::ResizeFocused {
            direction: Direction::Left,
            fine: false,
        }),
        Key::Char('l') => Outcome::Action(Action::ResizeFocused {
            direction: Direction::Right,
            fine: false,
        }),
        Key::Char('j') => Outcome::Action(Action::ResizeFocused {
            direction: Direction::Down,
            fine: false,
        }),
        Key::Char('k') => Outcome::Action(Action::ResizeFocused {
            direction: Direction::Up,
            fine: false,
        }),
        Key::Char('H') => Outcome::Action(Action::ResizeFocused {
            direction: Direction::Left,
            fine: true,
        }),
        Key::Char('L') => Outcome::Action(Action::ResizeFocused {
            direction: Direction::Right,
            fine: true,
        }),
        Key::Char('J') => Outcome::Action(Action::ResizeFocused {
            direction: Direction::Down,
            fine: true,
        }),
        Key::Char('K') => Outcome::Action(Action::ResizeFocused {
            direction: Direction::Up,
            fine: true,
        }),
        _ => Outcome::Consumed,
    }
}

fn handle_move(key: Key, state: &mut InputState) -> Outcome {
    match key {
        Key::Esc | Key::Enter => {
            state.mode = Mode::Normal;
            Outcome::Consumed
        }
        Key::Char('h') => Outcome::Action(Action::MoveFloating {
            direction: Direction::Left,
            fine: false,
        }),
        Key::Char('l') => Outcome::Action(Action::MoveFloating {
            direction: Direction::Right,
            fine: false,
        }),
        Key::Char('j') => Outcome::Action(Action::MoveFloating {
            direction: Direction::Down,
            fine: false,
        }),
        Key::Char('k') => Outcome::Action(Action::MoveFloating {
            direction: Direction::Up,
            fine: false,
        }),
        Key::Char('H') => Outcome::Action(Action::MoveFloating {
            direction: Direction::Left,
            fine: true,
        }),
        Key::Char('L') => Outcome::Action(Action::MoveFloating {
            direction: Direction::Right,
            fine: true,
        }),
        Key::Char('J') => Outcome::Action(Action::MoveFloating {
            direction: Direction::Down,
            fine: true,
        }),
        Key::Char('K') => Outcome::Action(Action::MoveFloating {
            direction: Direction::Up,
            fine: true,
        }),
        _ => Outcome::Consumed,
    }
}

fn forward_or_swallow(options: HandleOptions) -> Outcome {
    if options.passthrough {
        Outcome::Forward
    } else {
        Outcome::Consumed
    }
}

/// Host pattern matching for passthrough sites (spec §7.1).
///
/// Patterns are exact hosts (`example.com`) or a leading wildcard for
/// subdomains (`*.example.com`). Matching is case-insensitive.
pub fn is_passthrough(host: &str, patterns: &[&str]) -> bool {
    let host = host.to_ascii_lowercase();
    patterns.iter().any(|pattern| {
        let pattern = pattern.to_ascii_lowercase();
        if let Some(suffix) = pattern.strip_prefix("*.") {
            host.len() > suffix.len()
                && host.ends_with(suffix)
                && host.as_bytes()[host.len() - suffix.len() - 1] == b'.'
        } else {
            host == pattern
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(passthrough: bool) -> HandleOptions {
        HandleOptions {
            prefix: '`',
            passthrough,
        }
    }

    fn press(key: Key, state: &mut InputState, passthrough: bool) -> Outcome {
        handle(key, state, options(passthrough))
    }

    #[test]
    fn normal_prompt_keys() {
        let mut state = InputState::default();
        assert_eq!(
            press(Key::Char(':'), &mut state, false),
            Outcome::Action(Action::OpenPrompt(PromptPrefill::Empty))
        );
        assert_eq!(
            press(Key::Char('o'), &mut state, false),
            Outcome::Action(Action::OpenPrompt(PromptPrefill::Open))
        );
        assert_eq!(
            press(Key::Char('O'), &mut state, false),
            Outcome::Action(Action::OpenPrompt(PromptPrefill::TabOpen))
        );
    }

    #[test]
    fn g_sequences() {
        let mut state = InputState::default();
        assert_eq!(press(Key::Char('g'), &mut state, false), Outcome::Consumed);
        assert_eq!(state.pending, vec![Key::Char('g')]);
        assert_eq!(
            press(Key::Char('g'), &mut state, false),
            Outcome::Action(Action::ScrollToTop)
        );
        assert!(state.pending.is_empty());

        press(Key::Char('g'), &mut state, false);
        assert_eq!(
            press(Key::Char('i'), &mut state, false),
            Outcome::Action(Action::FocusFirstEditable)
        );

        press(Key::Char('g'), &mut state, false);
        assert_eq!(
            press(Key::Char('o'), &mut state, false),
            Outcome::Action(Action::OpenPrompt(PromptPrefill::OpenCurrent))
        );
    }

    #[test]
    fn hint_new_tab_sequences() {
        let mut state = InputState::default();
        assert_eq!(press(Key::Char(';'), &mut state, false), Outcome::Consumed);
        assert_eq!(state.pending, vec![Key::Char(';')]);
        assert_eq!(
            press(Key::Char('t'), &mut state, false),
            Outcome::Action(Action::HintNewTab { background: false })
        );

        press(Key::Char(';'), &mut state, false);
        assert_eq!(
            press(Key::Char('T'), &mut state, false),
            Outcome::Action(Action::HintNewTab { background: true })
        );
    }

    #[test]
    fn prefix_tiled_pane_commands() {
        let mut state = InputState::default();
        for (key, action) in [
            (
                '%',
                Action::SplitPane {
                    axis: Axis::Horizontal,
                },
            ),
            (
                '"',
                Action::SplitPane {
                    axis: Axis::Vertical,
                },
            ),
            ('h', Action::FocusDirection(Direction::Left)),
            ('j', Action::FocusDirection(Direction::Down)),
            ('k', Action::FocusDirection(Direction::Up)),
            ('l', Action::FocusDirection(Direction::Right)),
            ('o', Action::FocusNextPane),
            ('x', Action::ClosePane),
            ('z', Action::ToggleZoom),
            ('r', Action::EnterResizeMode),
        ] {
            press(Key::Char('`'), &mut state, false);
            assert_eq!(
                press(Key::Char(key), &mut state, false),
                Outcome::Action(action)
            );
            assert_eq!(state.mode, Mode::Normal);
        }
    }

    #[test]
    fn prefix_floating_commands() {
        let mut state = InputState::default();
        for (key, action) in [
            ('f', Action::NewTabFloat),
            ('g', Action::NewGlobalFloat),
            ('F', Action::ToggleFloat),
            ('G', Action::ToggleFloatScope),
            ('W', Action::ToggleFloatingVisible),
            ('m', Action::EnterMoveMode),
        ] {
            press(Key::Char('`'), &mut state, false);
            assert_eq!(
                press(Key::Char(key), &mut state, false),
                Outcome::Action(action)
            );
            assert_eq!(state.mode, Mode::Normal);
        }
    }

    #[test]
    fn hint_float_sequences() {
        let mut state = InputState::default();
        press(Key::Char(';'), &mut state, false);
        assert_eq!(
            press(Key::Char('w'), &mut state, false),
            Outcome::Action(Action::HintFloat { global: false })
        );
        press(Key::Char(';'), &mut state, false);
        assert_eq!(
            press(Key::Char('g'), &mut state, false),
            Outcome::Action(Action::HintFloat { global: true })
        );
    }

    #[test]
    fn move_mode_actions_and_exit() {
        let mut state = InputState {
            mode: Mode::Move,
            ..Default::default()
        };
        assert_eq!(
            press(Key::Char('h'), &mut state, false),
            Outcome::Action(Action::MoveFloating {
                direction: Direction::Left,
                fine: false
            })
        );
        assert_eq!(
            press(Key::Char('L'), &mut state, false),
            Outcome::Action(Action::MoveFloating {
                direction: Direction::Right,
                fine: true
            })
        );
        assert_eq!(state.mode, Mode::Move);
        assert_eq!(press(Key::Esc, &mut state, false), Outcome::Consumed);
        assert_eq!(state.mode, Mode::Normal);
        state.mode = Mode::Move;
        assert_eq!(press(Key::Enter, &mut state, false), Outcome::Consumed);
        assert_eq!(state.mode, Mode::Normal);
    }

    #[test]
    fn prefix_arrows_focus() {
        let mut state = InputState::default();
        for (key, direction) in [
            (Key::Left, Direction::Left),
            (Key::Down, Direction::Down),
            (Key::Up, Direction::Up),
            (Key::Right, Direction::Right),
        ] {
            press(Key::Char('`'), &mut state, false);
            assert_eq!(
                press(key, &mut state, false),
                Outcome::Action(Action::FocusDirection(direction))
            );
        }
    }

    #[test]
    fn resize_mode_actions_and_exit() {
        let mut state = InputState {
            mode: Mode::Resize,
            ..Default::default()
        };
        assert_eq!(
            press(Key::Char('h'), &mut state, false),
            Outcome::Action(Action::ResizeFocused {
                direction: Direction::Left,
                fine: false
            })
        );
        assert_eq!(
            press(Key::Char('H'), &mut state, false),
            Outcome::Action(Action::ResizeFocused {
                direction: Direction::Left,
                fine: true
            })
        );
        assert_eq!(state.mode, Mode::Resize);
        assert_eq!(press(Key::Esc, &mut state, false), Outcome::Consumed);
        assert_eq!(state.mode, Mode::Normal);

        state.mode = Mode::Resize;
        assert_eq!(press(Key::Enter, &mut state, false), Outcome::Consumed);
        assert_eq!(state.mode, Mode::Normal);
    }

    #[test]
    fn hint_split_sequences() {
        let mut state = InputState::default();
        assert_eq!(
            press(Key::Char('F'), &mut state, false),
            Outcome::Action(Action::HintSplit {
                axis: SplitAxis::Auto
            })
        );

        press(Key::Char(';'), &mut state, false);
        assert_eq!(
            press(Key::Char('v'), &mut state, false),
            Outcome::Action(Action::HintSplit {
                axis: SplitAxis::Horizontal
            })
        );

        press(Key::Char(';'), &mut state, false);
        assert_eq!(
            press(Key::Char('s'), &mut state, false),
            Outcome::Action(Action::HintSplit {
                axis: SplitAxis::Vertical
            })
        );
    }

    #[test]
    fn escape_cancels_pending_and_forwards() {
        let mut state = InputState::default();
        press(Key::Char('g'), &mut state, false);
        assert_eq!(press(Key::Esc, &mut state, false), Outcome::Forward);
        assert!(state.pending.is_empty());
    }

    #[test]
    fn normal_navigation_actions() {
        let mut state = InputState::default();
        for (key, action) in [
            (Key::Char('j'), Action::ScrollDown),
            (Key::Char('k'), Action::ScrollUp),
            (Key::Char('h'), Action::ScrollLeft),
            (Key::Char('l'), Action::ScrollRight),
            (Key::Char('d'), Action::HalfPageDown),
            (Key::Char('u'), Action::HalfPageUp),
            (Key::Char('G'), Action::ScrollToBottom),
            (Key::Char('H'), Action::HistoryBack),
            (Key::Char('L'), Action::HistoryForward),
            (Key::Char('r'), Action::Reload),
            (Key::Char('f'), Action::FollowHints),
        ] {
            assert_eq!(press(key, &mut state, false), Outcome::Action(action));
        }
    }

    #[test]
    fn unmapped_normal_keys_swallow_or_passthrough() {
        let mut state = InputState::default();
        assert_eq!(press(Key::Char('x'), &mut state, false), Outcome::Consumed);
        assert_eq!(press(Key::Char('x'), &mut state, true), Outcome::Forward);
        // Esc always reaches the page.
        assert_eq!(press(Key::Esc, &mut state, false), Outcome::Forward);
    }

    #[test]
    fn insert_mode_and_escape_blur() {
        let mut state = InputState::default();
        assert_eq!(press(Key::Char('i'), &mut state, false), Outcome::Consumed);
        assert_eq!(state.mode, Mode::Insert);
        assert_eq!(press(Key::Char('j'), &mut state, false), Outcome::Forward);
        assert_eq!(
            press(Key::Esc, &mut state, false),
            Outcome::Action(Action::BlurActiveElement)
        );
        assert_eq!(state.mode, Mode::Normal);
    }

    #[test]
    fn prefix_literal_backtick_and_timeout_state() {
        let mut state = InputState::default();
        assert_eq!(press(Key::Char('`'), &mut state, false), Outcome::Consumed);
        assert_eq!(state.mode, Mode::Prefix);
        assert_eq!(state.prefix_previous, Mode::Normal);

        // Second prefix forwards a literal backtick and restores the mode.
        assert_eq!(press(Key::Char('`'), &mut state, false), Outcome::Forward);
        assert_eq!(state.mode, Mode::Normal);

        // Esc cancels.
        press(Key::Char('`'), &mut state, false);
        assert_eq!(press(Key::Esc, &mut state, false), Outcome::Consumed);
        assert_eq!(state.mode, Mode::Normal);

        // Unknown command keys cancel too.
        press(Key::Char('`'), &mut state, false);
        assert_eq!(press(Key::Char('y'), &mut state, false), Outcome::Consumed);
        assert_eq!(state.mode, Mode::Normal);
    }

    #[test]
    fn prefix_from_insert_restores_insert_on_cancel() {
        let mut state = InputState {
            mode: Mode::Insert,
            ..Default::default()
        };
        press(Key::Char('`'), &mut state, false);
        assert_eq!(state.mode, Mode::Prefix);
        assert_eq!(state.prefix_previous, Mode::Insert);
        press(Key::Esc, &mut state, false);
        assert_eq!(state.mode, Mode::Insert);
    }

    #[test]
    fn prefix_tab_commands() {
        let mut state = InputState::default();
        for (key, action) in [
            ('c', Action::NewTab),
            ('n', Action::NextTab),
            ('p', Action::PrevTab),
            ('0', Action::GoToTab(0)),
            ('3', Action::GoToTab(3)),
            ('&', Action::CloseTab),
        ] {
            press(Key::Char('`'), &mut state, false);
            assert_eq!(state.mode, Mode::Prefix);
            assert_eq!(
                press(Key::Char(key), &mut state, false),
                Outcome::Action(action)
            );
            assert_eq!(state.mode, Mode::Normal);
        }
    }

    #[test]
    fn help_overlay_is_modal() {
        let mut state = InputState::default();
        assert_eq!(press(Key::Char('?'), &mut state, false), Outcome::Consumed);
        assert_eq!(state.help, Some(HelpKind::Normal));

        // Other keys are swallowed.
        assert_eq!(press(Key::Char('j'), &mut state, false), Outcome::Consumed);
        assert_eq!(state.help, Some(HelpKind::Normal));

        // ? closes.
        assert_eq!(press(Key::Char('?'), &mut state, false), Outcome::Consumed);
        assert_eq!(state.help, None);

        // Prefix help: `? then ? closes, and mode is Normal.
        press(Key::Char('`'), &mut state, false);
        assert_eq!(press(Key::Char('?'), &mut state, false), Outcome::Consumed);
        assert_eq!(state.help, Some(HelpKind::Prefix));
        assert_eq!(state.mode, Mode::Normal);
        assert_eq!(press(Key::Esc, &mut state, false), Outcome::Consumed);
        assert_eq!(state.help, None);
    }

    #[test]
    fn command_line_editing() {
        let mut line = CommandLine::with_text("open ");
        assert_eq!(line.cursor, 5);

        line.insert('a');
        assert_eq!(line.text, "open a");
        assert_eq!(line.cursor, 6);

        line.left();
        line.insert('b');
        assert_eq!(line.text, "open ba");
        assert_eq!(line.cursor, 6);

        line.backspace();
        assert_eq!(line.text, "open a");
        assert_eq!(line.cursor, 5);

        line.right();
        assert_eq!(line.cursor, 6);

        line.clear();
        assert_eq!(
            line,
            CommandLine {
                text: String::new(),
                cursor: 0
            }
        );
    }

    #[test]
    fn command_mode_submits_and_cancels() {
        let mut state = InputState {
            mode: Mode::Command,
            command: Some(CommandLine::with_text("quit")),
            ..Default::default()
        };
        assert_eq!(
            press(Key::Enter, &mut state, false),
            Outcome::Action(Action::SubmitPrompt("quit".into()))
        );
        assert_eq!(state.mode, Mode::Normal);
        assert!(state.command.is_none());

        state.mode = Mode::Command;
        state.command = Some(CommandLine::with_text("open "));
        assert_eq!(
            press(Key::Esc, &mut state, false),
            Outcome::Action(Action::CancelPrompt)
        );
        assert_eq!(state.mode, Mode::Normal);
    }

    #[test]
    fn insert_and_backspace_unicode() {
        let mut line = CommandLine::with_text("é");
        assert_eq!(line.cursor, 2);
        line.backspace();
        assert_eq!(line.text, "");
        assert_eq!(line.cursor, 0);
        line.insert('ü');
        assert_eq!(line.text, "ü");
    }

    #[test]
    fn passthrough_host_matching() {
        assert!(is_passthrough("example.com", &["example.com"]));
        assert!(is_passthrough("EXAMPLE.com", &["example.com"]));
        assert!(!is_passthrough("www.example.com", &["example.com"]));
        assert!(is_passthrough("www.example.com", &["*.example.com"]));
        assert!(is_passthrough("a.b.example.com", &["*.example.com"]));
        assert!(!is_passthrough("example.com", &["*.example.com"]));
        assert!(!is_passthrough("notexample.com", &["*.example.com"]));
        assert!(!is_passthrough(
            "example.org",
            &["example.com", "*.example.net"]
        ));
    }
}
