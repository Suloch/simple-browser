//! Hardcoded configuration for v0.
//!
//! All tunables live here so a config file can be added later without touching
//! call sites (spec §3, §6).

#[allow(dead_code)] // v0 exposes every tunable here even before it is consumed
#[derive(Clone, Debug)]
pub struct Config {
    /// Key that starts a window-management command (spec §7.2).
    pub prefix: char,
    pub status_bar: StatusBarPos,
    pub hint_chars: &'static str,
    pub scroll_step_px: f32,
    pub start_page: &'static str,
    pub search_url: &'static str,
    pub min_pane_size: (f32, f32),
    /// Hosts where unmapped Normal-mode keys are forwarded to the page (§7.1).
    /// Exact hosts or `*.` subdomain patterns. Empty in v0; to try it, add e.g.
    /// `&["example.com", "*.internal.example"]` and rebuild.
    pub passthrough_sites: &'static [&'static str],
}

#[allow(dead_code)] // Bottom is a v0 config option, implemented later
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusBarPos {
    Top,
    Bottom,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            prefix: '`',
            status_bar: StatusBarPos::Top,
            hint_chars: "asdfghjkl",
            scroll_step_px: 60.0,
            start_page: "about:start",
            search_url: "https://duckduckgo.com/?q={}",
            min_pane_size: (200.0, 100.0),
            passthrough_sites: &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_v0_spec() {
        let config = Config::default();
        assert_eq!(config.prefix, '`');
        assert_eq!(config.status_bar, StatusBarPos::Top);
        assert_eq!(config.start_page, "about:start");
        assert_eq!(config.search_url, "https://duckduckgo.com/?q={}");
        assert!(config.passthrough_sites.is_empty());
    }
}
