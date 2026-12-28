use ratatui::style::Color;
use serde::{Deserialize, Serialize};

/// Theme configuration with color definitions for the UI.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Theme {
    /// Background color for normal elements
    #[serde(default = "default_background")]
    pub background: SerdeColor,

    /// Foreground color for normal text
    #[serde(default = "default_foreground")]
    pub foreground: SerdeColor,

    /// Highlight color for selected items
    #[serde(default = "default_selected")]
    pub selected: SerdeColor,

    /// Accent color for special items
    #[serde(default = "default_accent")]
    pub accent: SerdeColor,

    /// Border color
    #[serde(default = "default_border")]
    pub border: SerdeColor,

    /// Header/title color
    #[serde(default = "default_header")]
    pub header: SerdeColor,

    /// Color for dimmed/secondary text
    #[serde(default = "default_dimmed")]
    pub dimmed: SerdeColor,

    /// Color for errors and warnings
    #[serde(default = "default_error")]
    pub error: SerdeColor,

    /// Color for success messages
    #[serde(default = "default_success")]
    pub success: SerdeColor,

    /// Color for warnings
    #[serde(default = "default_warning")]
    pub warning: SerdeColor,

    /// Status bar background
    #[serde(default = "default_status_bg")]
    pub status_bg: SerdeColor,

    /// Status bar foreground
    #[serde(default = "default_status_fg")]
    pub status_fg: SerdeColor,

    /// Color for links/URLs
    #[serde(default = "default_link")]
    pub link: SerdeColor,
}

/// Wrapper for Color that implements Serialize/Deserialize.
#[derive(Clone, Debug)]
pub struct SerdeColor(pub Color);

impl Default for Theme {
    fn default() -> Self {
        Self::default_theme()
    }
}

impl Theme {
    /// Default theme (current hardcoded colors).
    pub fn default_theme() -> Self {
        Theme {
            background: default_background(),
            foreground: default_foreground(),
            selected: default_selected(),
            accent: default_accent(),
            border: default_border(),
            header: default_header(),
            dimmed: default_dimmed(),
            error: default_error(),
            success: default_success(),
            warning: default_warning(),
            status_bg: default_status_bg(),
            status_fg: default_status_fg(),
            link: default_link(),
        }
    }

    /// Dracula theme.
    pub fn dracula() -> Self {
        Theme {
            background: SerdeColor(Color::Rgb(40, 42, 54)), // #282a36
            foreground: SerdeColor(Color::Rgb(248, 248, 242)), // #f8f8f2
            selected: SerdeColor(Color::Rgb(68, 71, 90)),   // #44475a
            accent: SerdeColor(Color::Rgb(255, 121, 198)),  // #ff79c6
            border: SerdeColor(Color::Rgb(98, 114, 164)),   // #6272a4
            header: SerdeColor(Color::Rgb(139, 233, 253)),  // #8be9fd (cyan)
            dimmed: SerdeColor(Color::Rgb(98, 114, 164)),   // #6272a4
            error: SerdeColor(Color::Rgb(255, 85, 85)),     // #ff5555
            success: SerdeColor(Color::Rgb(80, 250, 123)),  // #50fa7b
            warning: SerdeColor(Color::Rgb(241, 250, 140)), // #f1fa8c
            status_bg: SerdeColor(Color::Rgb(68, 71, 90)),  // #44475a
            status_fg: SerdeColor(Color::Rgb(248, 248, 242)), // #f8f8f2
            link: SerdeColor(Color::Rgb(189, 147, 249)),    // #bd93f9 (purple)
        }
    }

    /// Tokyo Night theme.
    pub fn tokyo_night() -> Self {
        Theme {
            background: SerdeColor(Color::Rgb(26, 27, 38)), // #1a1b26
            foreground: SerdeColor(Color::Rgb(192, 202, 245)), // #c0caf5
            selected: SerdeColor(Color::Rgb(41, 46, 66)),   // #292e42
            accent: SerdeColor(Color::Rgb(187, 154, 247)),  // #bb9af7 (purple)
            border: SerdeColor(Color::Rgb(86, 95, 137)),    // #565f89
            header: SerdeColor(Color::Rgb(125, 207, 255)),  // #7dcfff (cyan)
            dimmed: SerdeColor(Color::Rgb(86, 95, 137)),    // #565f89
            error: SerdeColor(Color::Rgb(247, 118, 142)),   // #f7768e
            success: SerdeColor(Color::Rgb(158, 206, 106)), // #9ece6a
            warning: SerdeColor(Color::Rgb(224, 175, 104)), // #e0af68
            status_bg: SerdeColor(Color::Rgb(30, 32, 48)),  // #1e2030
            status_fg: SerdeColor(Color::Rgb(192, 202, 245)), // #c0caf5
            link: SerdeColor(Color::Rgb(125, 207, 255)),    // #7dcfff
        }
    }

    /// Catppuccin Mocha theme.
    pub fn catppuccin_mocha() -> Self {
        Theme {
            background: SerdeColor(Color::Rgb(30, 30, 46)), // #1e1e2e base
            foreground: SerdeColor(Color::Rgb(205, 214, 244)), // #cdd6f4 text
            selected: SerdeColor(Color::Rgb(49, 50, 68)),   // #313244 surface0
            accent: SerdeColor(Color::Rgb(203, 166, 247)),  // #cba6f7 mauve
            border: SerdeColor(Color::Rgb(108, 112, 134)),  // #6c7086 overlay0
            header: SerdeColor(Color::Rgb(137, 220, 235)),  // #89dceb sky
            dimmed: SerdeColor(Color::Rgb(108, 112, 134)),  // #6c7086 overlay0
            error: SerdeColor(Color::Rgb(243, 139, 168)),   // #f38ba8 red
            success: SerdeColor(Color::Rgb(166, 227, 161)), // #a6e3a1 green
            warning: SerdeColor(Color::Rgb(249, 226, 175)), // #f9e2af yellow
            status_bg: SerdeColor(Color::Rgb(49, 50, 68)),  // #313244 surface0
            status_fg: SerdeColor(Color::Rgb(205, 214, 244)), // #cdd6f4 text
            link: SerdeColor(Color::Rgb(137, 180, 250)),    // #89b4fa blue
        }
    }

    /// Nord theme.
    pub fn nord() -> Self {
        Theme {
            background: SerdeColor(Color::Rgb(46, 52, 64)), // #2e3440 nord0
            foreground: SerdeColor(Color::Rgb(236, 239, 244)), // #eceff4 nord6
            selected: SerdeColor(Color::Rgb(67, 76, 94)),   // #434c5e nord2
            accent: SerdeColor(Color::Rgb(136, 192, 208)),  // #88c0d0 nord8
            border: SerdeColor(Color::Rgb(76, 86, 106)),    // #4c566a nord3
            header: SerdeColor(Color::Rgb(129, 161, 193)),  // #81a1c1 nord9
            dimmed: SerdeColor(Color::Rgb(76, 86, 106)),    // #4c566a nord3
            error: SerdeColor(Color::Rgb(191, 97, 106)),    // #bf616a nord11
            success: SerdeColor(Color::Rgb(163, 190, 140)), // #a3be8c nord14
            warning: SerdeColor(Color::Rgb(235, 203, 139)), // #ebcb8b nord13
            status_bg: SerdeColor(Color::Rgb(59, 66, 82)),  // #3b4252 nord1
            status_fg: SerdeColor(Color::Rgb(236, 239, 244)), // #eceff4 nord6
            link: SerdeColor(Color::Rgb(94, 129, 172)),     // #5e81ac nord10
        }
    }

    /// Get theme by name. Returns `None` for unknown names.
    pub fn by_name(name: &str) -> Option<Self> {
        match name.to_lowercase().as_str() {
            "default" => Some(Self::default_theme()),
            "dracula" => Some(Self::dracula()),
            "tokyo-night" | "tokyonight" => Some(Self::tokyo_night()),
            "catppuccin-mocha" | "catppuccin_mocha" | "catppuccin" => {
                Some(Self::catppuccin_mocha())
            }
            "nord" => Some(Self::nord()),
            _ => None,
        }
    }

    /// Cycle to the next theme, returning the new theme name.
    pub fn next_theme_name(current: &str) -> &'static str {
        let idx = AVAILABLE_THEMES
            .iter()
            .position(|&name| name == current)
            .unwrap_or(0);
        AVAILABLE_THEMES[(idx + 1) % AVAILABLE_THEMES.len()]
    }
}

/// All built-in theme names, in cycle order.
pub const AVAILABLE_THEMES: &[&str] = &[
    "default",
    "dracula",
    "tokyo-night",
    "catppuccin-mocha",
    "nord",
];

// Default color functions for serde defaults
fn default_background() -> SerdeColor {
    SerdeColor(Color::Reset)
}

fn default_foreground() -> SerdeColor {
    SerdeColor(Color::White)
}

fn default_selected() -> SerdeColor {
    SerdeColor(Color::Reset) // Will use reversed style
}

fn default_accent() -> SerdeColor {
    SerdeColor(Color::Cyan)
}

fn default_border() -> SerdeColor {
    SerdeColor(Color::White)
}

fn default_header() -> SerdeColor {
    SerdeColor(Color::Cyan)
}

fn default_dimmed() -> SerdeColor {
    SerdeColor(Color::DarkGray)
}

fn default_error() -> SerdeColor {
    SerdeColor(Color::Red)
}

fn default_success() -> SerdeColor {
    SerdeColor(Color::Green)
}

fn default_warning() -> SerdeColor {
    SerdeColor(Color::Yellow)
}

fn default_status_bg() -> SerdeColor {
    SerdeColor(Color::DarkGray)
}

fn default_status_fg() -> SerdeColor {
    SerdeColor(Color::White)
}

fn default_link() -> SerdeColor {
    SerdeColor(Color::Blue)
}

// Serde implementation for SerdeColor
impl Serialize for SerdeColor {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self.0 {
            Color::Reset => serializer.serialize_str("reset"),
            Color::Black => serializer.serialize_str("black"),
            Color::Red => serializer.serialize_str("red"),
            Color::Green => serializer.serialize_str("green"),
            Color::Yellow => serializer.serialize_str("yellow"),
            Color::Blue => serializer.serialize_str("blue"),
            Color::Magenta => serializer.serialize_str("magenta"),
            Color::Cyan => serializer.serialize_str("cyan"),
            Color::Gray => serializer.serialize_str("gray"),
            Color::DarkGray => serializer.serialize_str("darkgray"),
            Color::LightRed => serializer.serialize_str("lightred"),
            Color::LightGreen => serializer.serialize_str("lightgreen"),
            Color::LightYellow => serializer.serialize_str("lightyellow"),
            Color::LightBlue => serializer.serialize_str("lightblue"),
            Color::LightMagenta => serializer.serialize_str("lightmagenta"),
            Color::LightCyan => serializer.serialize_str("lightcyan"),
            Color::White => serializer.serialize_str("white"),
            Color::Rgb(r, g, b) => {
                serializer.serialize_str(&format!("#{:02x}{:02x}{:02x}", r, g, b))
            }
            Color::Indexed(i) => serializer.serialize_u8(i),
        }
    }
}

impl<'de> Deserialize<'de> for SerdeColor {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;

        let s = String::deserialize(deserializer)?;

        // Handle hex colors (#rrggbb)
        if s.starts_with('#') {
            if s.len() != 7 {
                return Err(D::Error::custom(format!("Invalid hex color: {}", s)));
            }
            let r = u8::from_str_radix(&s[1..3], 16).map_err(D::Error::custom)?;
            let g = u8::from_str_radix(&s[3..5], 16).map_err(D::Error::custom)?;
            let b = u8::from_str_radix(&s[5..7], 16).map_err(D::Error::custom)?;
            return Ok(SerdeColor(Color::Rgb(r, g, b)));
        }

        // Handle named colors
        let color = match s.to_lowercase().as_str() {
            "reset" => Color::Reset,
            "black" => Color::Black,
            "red" => Color::Red,
            "green" => Color::Green,
            "yellow" => Color::Yellow,
            "blue" => Color::Blue,
            "magenta" => Color::Magenta,
            "cyan" => Color::Cyan,
            "gray" => Color::Gray,
            "darkgray" | "dark-gray" => Color::DarkGray,
            "lightred" | "light-red" => Color::LightRed,
            "lightgreen" | "light-green" => Color::LightGreen,
            "lightyellow" | "light-yellow" => Color::LightYellow,
            "lightblue" | "light-blue" => Color::LightBlue,
            "lightmagenta" | "light-magenta" => Color::LightMagenta,
            "lightcyan" | "light-cyan" => Color::LightCyan,
            "white" => Color::White,
            _ => {
                // Try parsing as indexed color (0-255)
                if let Ok(i) = s.parse::<u8>() {
                    Color::Indexed(i)
                } else {
                    return Err(D::Error::custom(format!("Unknown color: {}", s)));
                }
            }
        };

        Ok(SerdeColor(color))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_theme_serialization() {
        let theme = Theme::default_theme();
        let json = serde_json::to_string(&theme).unwrap();
        let deserialized: Theme = serde_json::from_str(&json).unwrap();

        // Basic check that serialization works
        assert!(json.contains("background"));
    }

    #[test]
    fn test_color_deserialization() {
        let json = r##""#ff5555""##;
        let color: SerdeColor = serde_json::from_str(json).unwrap();
        match color.0 {
            Color::Rgb(255, 85, 85) => (),
            _ => panic!("Expected RGB(255, 85, 85)"),
        }
    }

    #[test]
    fn test_named_color_deserialization() {
        let json = r#""cyan""#;
        let color: SerdeColor = serde_json::from_str(json).unwrap();
        match color.0 {
            Color::Cyan => (),
            _ => panic!("Expected Cyan"),
        }
    }

    #[test]
    fn test_theme_by_name() {
        assert!(Theme::by_name("default").is_some());
        assert!(Theme::by_name("dracula").is_some());
        assert!(Theme::by_name("tokyo-night").is_some());
        assert!(Theme::by_name("unknown").is_none());
    }

    #[test]
    fn test_theme_registry_has_minimum_four_themes() {
        assert!(
            AVAILABLE_THEMES.len() >= 4,
            "Registry must contain at least 4 themes, found {}",
            AVAILABLE_THEMES.len()
        );
    }

    #[test]
    fn test_all_registry_themes_resolve() {
        for theme_name in AVAILABLE_THEMES {
            assert!(
                Theme::by_name(theme_name).is_some(),
                "AVAILABLE_THEMES entry '{}' must resolve via by_name",
                theme_name
            );
        }
    }

    #[test]
    fn test_catppuccin_mocha_exists() {
        let theme = Theme::by_name("catppuccin-mocha");
        assert!(theme.is_some(), "catppuccin-mocha theme must be registered");
    }

    #[test]
    fn test_nord_exists() {
        let theme = Theme::by_name("nord");
        assert!(theme.is_some(), "nord theme must be registered");
    }

    #[test]
    fn test_themes_produce_distinct_accent_colors() {
        let default_accent = Theme::default_theme().accent.0;
        let dracula_accent = Theme::dracula().accent.0;
        let tokyo_accent = Theme::tokyo_night().accent.0;
        let catppuccin_accent = Theme::catppuccin_mocha().accent.0;
        let nord_accent = Theme::nord().accent.0;

        // Each theme's accent should differ from at least one other
        let accents = [
            default_accent,
            dracula_accent,
            tokyo_accent,
            catppuccin_accent,
            nord_accent,
        ];
        let unique_count = accents
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();
        assert!(
            unique_count > 1,
            "Themes must produce distinct accent colors, but all {} were identical",
            accents.len()
        );
    }

    #[test]
    fn test_next_theme_name_cycles() {
        let first = AVAILABLE_THEMES[0];
        let mut current = first;
        let mut visited = Vec::new();
        loop {
            visited.push(current);
            current = Theme::next_theme_name(current);
            if current == first {
                break;
            }
            if visited.len() > AVAILABLE_THEMES.len() {
                panic!("next_theme_name did not complete a full cycle");
            }
        }
        assert_eq!(
            visited.len(),
            AVAILABLE_THEMES.len(),
            "cycle must visit every theme exactly once"
        );
    }

    #[test]
    fn test_set_theme_invalid_name_returns_none() {
        assert!(Theme::by_name("not-a-theme").is_none());
        assert!(Theme::by_name("").is_none());
        assert!(Theme::by_name("gruvbox").is_none()); // unregistered theme
    }

    #[test]
    fn test_theme_case_insensitive_lookup() {
        // by_name normalizes to lowercase before matching
        assert!(Theme::by_name("DRACULA").is_some());
        assert!(Theme::by_name("dracula").is_some());
        assert!(Theme::by_name("Dracula").is_some());
        assert!(Theme::by_name("TOKYO-NIGHT").is_some());
    }
}
