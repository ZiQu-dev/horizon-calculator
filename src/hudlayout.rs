//! Where the HUD panel sits on screen: one of four corners, and compact or full.
//! Pure: only `std`, no panics on any input.

/// Horizontal margin from the screen edge, and the top margin, in GUI pixels.
const MARGIN: f32 = 4.0;
/// Space kept clear above the bottom edge for the hotbar and hearts.
const BOTTOM_CLEAR: f32 = 48.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Corner {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    fn name(self) -> &'static str {
        match self {
            Corner::TopLeft => "top-left",
            Corner::TopRight => "top-right",
            Corner::BottomLeft => "bottom-left",
            Corner::BottomRight => "bottom-right",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub corner: Corner,
    pub compact: bool,
}

impl Layout {
    /// Reads whitespace-separated words; unreadable words are ignored, so each part that is
    /// missing or unreadable keeps its default.
    pub fn parse(text: &str) -> Layout {
        let mut layout = Layout::default();
        for word in text.split_whitespace() {
            layout.apply(word);
        }
        layout
    }

    /// One line, for example `top-left full\n`.
    pub fn serialize(&self) -> String {
        let size = if self.compact { "compact" } else { "full" };
        format!("{} {}\n", self.corner.name(), size)
    }

    /// Applies one word (case-insensitive). Returns false and changes nothing for an unknown word.
    pub fn apply(&mut self, word: &str) -> bool {
        match word.trim().to_ascii_lowercase().as_str() {
            "top-left" | "tl" => self.corner = Corner::TopLeft,
            "top-right" | "tr" => self.corner = Corner::TopRight,
            "bottom-left" | "bl" => self.corner = Corner::BottomLeft,
            "bottom-right" | "br" => self.corner = Corner::BottomRight,
            "compact" => self.compact = true,
            "full" => self.compact = false,
            _ => return false,
        }
        true
    }

    /// Whether the open chat covers this corner: its lines run up the left side of the screen.
    pub fn under_chat(&self) -> bool {
        matches!(self.corner, Corner::TopLeft | Corner::BottomLeft)
    }

    /// Top-left of the panel in GUI pixels, for a screen of `screen` size and a panel of `panel` size.
    /// Never negative; non-finite input gives `[4, 4]`.
    pub fn origin(&self, screen: [f32; 2], panel: [f32; 2]) -> [f32; 2] {
        let fallback = [MARGIN, MARGIN];
        if !screen.iter().chain(panel.iter()).all(|v| v.is_finite()) {
            return fallback;
        }
        let [screen_w, screen_h] = screen;
        let [panel_w, panel_h] = panel;
        let x = match self.corner {
            Corner::TopLeft | Corner::BottomLeft => MARGIN,
            Corner::TopRight | Corner::BottomRight => screen_w - MARGIN - panel_w,
        };
        let y = match self.corner {
            Corner::TopLeft | Corner::TopRight => MARGIN,
            Corner::BottomLeft | Corner::BottomRight => screen_h - BOTTOM_CLEAR - panel_h,
        };
        [clamp_axis(x), clamp_axis(y)]
    }
}

fn clamp_axis(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        MARGIN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_words_and_keeps_defaults_for_the_rest() {
        assert_eq!(
            Layout::parse("bottom-right compact"),
            Layout {
                corner: Corner::BottomRight,
                compact: true
            }
        );
        assert_eq!(
            Layout::parse("TR"),
            Layout {
                corner: Corner::TopRight,
                compact: false
            }
        );
        assert_eq!(
            Layout::parse("  bl\n compact  "),
            Layout {
                corner: Corner::BottomLeft,
                compact: true
            }
        );
        assert_eq!(
            Layout::parse("compact"),
            Layout {
                corner: Corner::TopLeft,
                compact: true
            }
        );
        assert_eq!(Layout::parse(""), Layout::default());
        assert_eq!(Layout::parse("sideways 12 %%"), Layout::default());
    }

    #[test]
    fn serialize_writes_one_line_and_round_trips() {
        assert_eq!(Layout::default().serialize(), "top-left full\n");
        let layout = Layout {
            corner: Corner::BottomRight,
            compact: true,
        };
        assert_eq!(layout.serialize(), "bottom-right compact\n");
        assert_eq!(Layout::parse(&layout.serialize()), layout);
    }

    #[test]
    fn apply_reports_unknown_words_and_changes_nothing() {
        let mut layout = Layout {
            corner: Corner::TopRight,
            compact: true,
        };
        assert!(!layout.apply("diagonal"));
        assert_eq!(
            layout,
            Layout {
                corner: Corner::TopRight,
                compact: true
            }
        );
        assert!(layout.apply("BR"));
        assert!(layout.apply("Full"));
        assert_eq!(
            layout,
            Layout {
                corner: Corner::BottomRight,
                compact: false
            }
        );
    }

    #[test]
    fn origin_uses_margins_and_the_hotbar_clearance() {
        // Screen 854x480, panel 100x50, hand-worked:
        // right: 854 - 4 - 100 = 750; bottom: 480 - 48 - 50 = 382.
        let screen = [854.0, 480.0];
        let panel = [100.0, 50.0];
        let at = |corner| {
            Layout {
                corner,
                compact: false,
            }
            .origin(screen, panel)
        };
        assert_eq!(at(Corner::TopLeft), [4.0, 4.0]);
        assert_eq!(at(Corner::TopRight), [750.0, 4.0]);
        assert_eq!(at(Corner::BottomLeft), [4.0, 382.0]);
        assert_eq!(at(Corner::BottomRight), [750.0, 382.0]);
    }

    #[test]
    fn origin_never_goes_negative_and_survives_non_finite_input() {
        // Panel bigger than the screen: 50 - 4 - 100 = -54 and 20 - 48 - 50 = -78, both clamp to 0.
        let layout = Layout {
            corner: Corner::BottomRight,
            compact: false,
        };
        assert_eq!(layout.origin([50.0, 20.0], [100.0, 50.0]), [0.0, 0.0]);
        assert_eq!(layout.origin([f32::NAN, 480.0], [100.0, 50.0]), [4.0, 4.0]);
        assert_eq!(
            layout.origin([854.0, 480.0], [f32::INFINITY, 50.0]),
            [4.0, 4.0]
        );
    }
}
