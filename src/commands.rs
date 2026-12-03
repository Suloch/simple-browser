//! Actions, command-line parsing and URL normalization (spec §7.5).
//!
//! Pure module: no Servo dependencies, fully unit-tested.

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use url::Url;

use crate::config::Config;
use crate::layout::{Axis, Direction};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitAxis {
    /// Split along the focused pane's longer dimension (hint `F`).
    Auto,
    Horizontal,
    Vertical,
}

/// Where a navigation should go once normalisation has run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavTarget {
    Url(Url),
    /// The built-in start page (`Config::start_page`, `about:start`).
    StartPage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptCommand {
    Open(NavTarget),
    TabOpen(NavTarget),
    Split(NavTarget),
    VSplit(NavTarget),
    Float(NavTarget),
    GFloat(NavTarget),
    Quit,
}

/// Commands the keymap can emit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Enter Command mode with the given pre-filled text.
    OpenPrompt(PromptPrefill),
    CancelPrompt,
    SubmitPrompt(String),
    Open(NavTarget),
    TabOpen(NavTarget),
    Split(NavTarget),
    VSplit(NavTarget),
    Float(NavTarget),
    GFloat(NavTarget),
    Quit,
    // Tabs (pulled forward from M4).
    NewTab,
    NextTab,
    PrevTab,
    GoToTab(usize),
    CloseTab,
    // Page navigation (M2).
    ScrollDown,
    ScrollUp,
    ScrollLeft,
    ScrollRight,
    HalfPageDown,
    HalfPageUp,
    ScrollToTop,
    ScrollToBottom,
    HistoryBack,
    HistoryForward,
    Reload,
    FocusFirstEditable,
    BlurActiveElement,
    // Hints (M3/M4/M5).
    FollowHints,
    HintNewTab {
        background: bool,
    },
    HintSplit {
        axis: SplitAxis,
    },
    HintFloat {
        global: bool,
    },
    // Floating panes (M6).
    NewTabFloat,
    NewGlobalFloat,
    ToggleFloat,
    ToggleFloatScope,
    ToggleFloatingVisible,
    EnterMoveMode,
    MoveFloating {
        direction: Direction,
        fine: bool,
    },
    // Tiled panes (M5).
    SplitPane {
        axis: Axis,
    },
    FocusDirection(Direction),
    FocusNextPane,
    ClosePane,
    ToggleZoom,
    EnterResizeMode,
    ResizeFocused {
        direction: Direction,
        fine: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptPrefill {
    Empty,
    Open,
    TabOpen,
    OpenCurrent,
}

impl PromptCommand {
    pub fn into_action(self) -> Action {
        match self {
            PromptCommand::Open(target) => Action::Open(target),
            PromptCommand::TabOpen(target) => Action::TabOpen(target),
            PromptCommand::Split(target) => Action::Split(target),
            PromptCommand::VSplit(target) => Action::VSplit(target),
            PromptCommand::Float(target) => Action::Float(target),
            PromptCommand::GFloat(target) => Action::GFloat(target),
            PromptCommand::Quit => Action::Quit,
        }
    }
}

/// Normalise user input into a navigation target (spec §7.5).
///
/// - `about:start` (or empty) → the start page
/// - an explicit scheme (`https://…`, `data:…`, `mailto:…`, …) → as is
/// - text with a dot or `localhost[:port]` and no spaces → `https://` prefix
/// - anything else → search via `Config::search_url`
pub fn normalize_url(input: &str, config: &Config) -> Result<NavTarget, String> {
    let raw = input.trim();
    if raw.is_empty() || raw == config.start_page || raw == "about:start" {
        return Ok(NavTarget::StartPage);
    }

    if has_explicit_scheme(raw) {
        return Url::parse(raw)
            .map(NavTarget::Url)
            .map_err(|error| format!("invalid URL: {error}"));
    }

    let no_spaces = !raw.chars().any(char::is_whitespace);
    if no_spaces && (raw.contains('.') || is_localhost(raw)) {
        let candidate = format!("https://{raw}");
        return Url::parse(&candidate)
            .map(NavTarget::Url)
            .map_err(|error| format!("invalid URL: {error}"));
    }

    let query = utf8_percent_encode(raw, NON_ALPHANUMERIC).to_string();
    let search = config.search_url.replace("{}", &query);
    Url::parse(&search)
        .map(NavTarget::Url)
        .map_err(|error| format!("invalid search URL: {error}"))
}

fn has_explicit_scheme(raw: &str) -> bool {
    let Some(colon) = raw.find(':') else {
        return false;
    };
    let scheme = &raw[..colon];
    let rest = &raw[colon + 1..];
    if scheme.is_empty()
        || !scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return false;
    }
    // `rest.starts_with("//")` covers http(s)/ftp/file and any `scheme://`.
    // Special schemes (about:, data:, mailto:) do not use `//`.
    matches!(
        scheme,
        "http" | "https" | "ftp" | "file" | "about" | "data" | "mailto"
    ) || rest.starts_with("//")
}

fn is_localhost(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix("localhost") else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let rest = match rest.strip_prefix(':') {
        Some(after_colon) => {
            let digits = after_colon
                .chars()
                .take_while(|character| character.is_ascii_digit())
                .count();
            if digits == 0 {
                return false;
            }
            &after_colon[digits..]
        }
        None => rest,
    };
    // Allow `localhost/path` as well as `localhost:8000/path`.
    rest.is_empty() || rest.starts_with('/')
}

/// Parse the text submitted from Command mode (spec §7.5).
pub fn parse_prompt(input: &str, config: &Config) -> Result<PromptCommand, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("empty command".to_string());
    }

    let mut parts = input.splitn(2, char::is_whitespace);
    let command = parts.next().unwrap_or_default();
    let argument = parts.next().unwrap_or_default().trim();

    let target = |argument: &str| normalize_url(argument, config);
    match command {
        "open" | "o" => Ok(PromptCommand::Open(target(argument)?)),
        "tabopen" | "t" => Ok(PromptCommand::TabOpen(target(argument)?)),
        "split" => Ok(PromptCommand::Split(target(argument)?)),
        "vsplit" => Ok(PromptCommand::VSplit(target(argument)?)),
        "float" => Ok(PromptCommand::Float(target(argument)?)),
        "gfloat" => Ok(PromptCommand::GFloat(target(argument)?)),
        "quit" | "q" if argument.is_empty() => Ok(PromptCommand::Quit),
        "quit" | "q" => Err(format!("{command} takes no arguments")),
        _ => Err(format!("unknown command: {command}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::default()
    }

    fn url(target: NavTarget) -> String {
        match target {
            NavTarget::Url(url) => url.to_string(),
            NavTarget::StartPage => "about:start".to_string(),
        }
    }

    #[test]
    fn empty_and_start_page_go_to_start() {
        assert_eq!(normalize_url("", &config()), Ok(NavTarget::StartPage));
        assert_eq!(
            normalize_url("  about:start ", &config()),
            Ok(NavTarget::StartPage)
        );
    }

    #[test]
    fn explicit_schemes_are_kept() {
        assert_eq!(
            url(normalize_url("https://servo.org", &config()).unwrap()),
            "https://servo.org/"
        );
        assert_eq!(
            url(normalize_url("http://example.com/x", &config()).unwrap()),
            "http://example.com/x"
        );
        assert_eq!(
            url(normalize_url("data:text/html,hi", &config()).unwrap()),
            "data:text/html,hi"
        );
        assert_eq!(
            url(normalize_url("about:blank", &config()).unwrap()),
            "about:blank"
        );
    }

    #[test]
    fn bare_domains_get_https() {
        assert_eq!(
            url(normalize_url("example.com", &config()).unwrap()),
            "https://example.com/"
        );
        assert_eq!(
            url(normalize_url("example.com/path?q=1", &config()).unwrap()),
            "https://example.com/path?q=1"
        );
    }

    #[test]
    fn localhost_gets_https() {
        assert_eq!(
            url(normalize_url("localhost", &config()).unwrap()),
            "https://localhost/"
        );
        assert_eq!(
            url(normalize_url("localhost:8000/x", &config()).unwrap()),
            "https://localhost:8000/x"
        );
    }

    #[test]
    fn non_urls_search() {
        assert_eq!(
            url(normalize_url("hello world", &config()).unwrap()),
            "https://duckduckgo.com/?q=hello%20world"
        );
        assert_eq!(
            url(normalize_url("servo browser", &config()).unwrap()),
            "https://duckduckgo.com/?q=servo%20browser"
        );
    }

    #[test]
    fn invalid_explicit_url_is_an_error() {
        assert!(normalize_url("http://", &config()).is_err());
    }

    #[test]
    fn prompt_commands_parse() {
        let config = config();
        assert_eq!(
            parse_prompt("open example.com", &config),
            Ok(PromptCommand::Open(NavTarget::Url(
                Url::parse("https://example.com/").unwrap()
            )))
        );
        assert_eq!(
            parse_prompt("o", &config),
            Ok(PromptCommand::Open(NavTarget::StartPage))
        );
        assert_eq!(
            parse_prompt("tabopen https://servo.org", &config),
            Ok(PromptCommand::TabOpen(NavTarget::Url(
                Url::parse("https://servo.org/").unwrap()
            )))
        );
        assert_eq!(
            parse_prompt("t", &config),
            Ok(PromptCommand::TabOpen(NavTarget::StartPage))
        );
        assert_eq!(
            parse_prompt("vsplit", &config),
            Ok(PromptCommand::VSplit(NavTarget::StartPage))
        );
        assert_eq!(parse_prompt("quit", &config), Ok(PromptCommand::Quit));
        assert_eq!(parse_prompt("q", &config), Ok(PromptCommand::Quit));
    }

    #[test]
    fn prompt_errors() {
        let config = config();
        assert!(parse_prompt("", &config).unwrap_err().contains("empty"));
        assert!(
            parse_prompt("frobnicate", &config)
                .unwrap_err()
                .contains("unknown command")
        );
        assert!(parse_prompt("quit now", &config).is_err());
    }
}
