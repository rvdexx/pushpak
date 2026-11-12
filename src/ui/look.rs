use std::sync::OnceLock;

use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::style::Color;

use super::palette;
use crate::config::{ColorMode, SymbolMode, TerminalConfig};

const RICH_TERMINALS: [&str; 4] = ["ghostty", "iTerm.app", "WezTerm", "kitty"];
const TRUECOLOR_ONLY_TERMINALS: [&str; 1] = ["vscode"];
const LIMITED_TERMINALS: [&str; 1] = ["Apple_Terminal"];
const MULTIPLEXERS: [&str; 1] = ["tmux"];
const RICH_MARKERS: [&str; 4] = [
    "GHOSTTY_RESOURCES_DIR",
    "ITERM_SESSION_ID",
    "KITTY_WINDOW_ID",
    "WEZTERM_EXECUTABLE",
];
const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
const CUBE_START: u8 = 16;
const GRAY_START: u8 = 232;
const GRAY_STEPS: u8 = 24;

const WIDE_SWAPS: [(&str, &str); 1] = [("🪷", "♦")];
const NARROW_SWAPS: [(&str, &str); 17] = [
    ("◆", "♦"),
    ("⚑", "!"),
    ("⚠", "!"),
    ("✦", "•"),
    ("◉", "●"),
    ("↻", "~"),
    ("◐", "≡"),
    ("▣", "■"),
    ("▤", "□"),
    ("⇄", "↔"),
    ("▦", "▪"),
    ("▯", "▫"),
    ("⎇", "»"),
    ("✓", "√"),
    ("✕", "×"),
    ("▏", "│"),
    ("▸", "►"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Traits {
    pub truecolor: bool,
    pub rich_symbols: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    truecolor: bool,
    plain_symbols: bool,
}

impl Look {
    pub fn for_config(cfg: &TerminalConfig) -> Self {
        Self::from_traits(cfg, detected())
    }

    pub fn from_traits(cfg: &TerminalConfig, traits: Traits) -> Self {
        let truecolor = match cfg.colors {
            ColorMode::Auto => traits.truecolor,
            ColorMode::TrueColor => true,
            ColorMode::Palette256 => false,
        };
        let plain_symbols = match cfg.symbols {
            SymbolMode::Auto => !traits.rich_symbols,
            SymbolMode::Rich => false,
            SymbolMode::Plain => true,
        };
        Self {
            truecolor,
            plain_symbols,
        }
    }

    pub fn finish(&self, buffer: &mut Buffer) {
        let width = usize::from(buffer.area.width.max(1));
        let cells = &mut buffer.content;
        for at in 0..cells.len() {
            let cell = &mut cells[at];
            if cell.bg == Color::Reset {
                cell.bg = palette::BG;
            }
            if cell.fg == Color::Reset {
                cell.fg = palette::TEXT;
            }
            if !self.truecolor {
                cell.fg = to_palette_256(cell.fg);
                cell.bg = to_palette_256(cell.bg);
            }
            if !self.plain_symbols {
                continue;
            }
            if let Some(plain) = swap(&WIDE_SWAPS, cell.symbol()) {
                cell.set_symbol(plain);
                let (fg, bg, modifier) = (cell.fg, cell.bg, cell.modifier);
                let next = at + 1;
                if next % width != 0 && next < cells.len() {
                    let filler = &mut cells[next];
                    filler.set_symbol(" ");
                    filler.set_diff_option(CellDiffOption::None);
                    filler.fg = fg;
                    filler.bg = bg;
                    filler.modifier = modifier;
                }
            } else if let Some(plain) = swap(&NARROW_SWAPS, cell.symbol()) {
                cell.set_symbol(plain);
            }
        }
    }
}

pub fn describe_colors(cfg: &TerminalConfig) -> &'static str {
    if Look::for_config(cfg).truecolor {
        "full colour"
    } else {
        "256 colours"
    }
}

pub fn describe_symbols(cfg: &TerminalConfig) -> &'static str {
    if Look::for_config(cfg).plain_symbols {
        "plain symbols"
    } else {
        "rich symbols"
    }
}

fn swap(table: &[(&str, &'static str)], symbol: &str) -> Option<&'static str> {
    table
        .iter()
        .find(|(rich, _)| *rich == symbol)
        .map(|(_, plain)| *plain)
}

fn detected() -> Traits {
    static TRAITS: OnceLock<Traits> = OnceLock::new();
    let traits = TRAITS.get_or_init(|| traits_from(|name| std::env::var(name).ok()));
    traits.to_owned()
}

pub fn traits_from(env: impl Fn(&str) -> Option<String>) -> Traits {
    let program = env("TERM_PROGRAM").unwrap_or_default();
    let term = env("TERM").unwrap_or_default();
    let says_truecolor =
        env("COLORTERM").is_some_and(|value| matches!(value.as_str(), "truecolor" | "24bit"));
    let behind_multiplexer = program.is_empty() || MULTIPLEXERS.contains(&program.as_str());
    if !behind_multiplexer {
        let rich = RICH_TERMINALS.contains(&program.as_str());
        let limited = LIMITED_TERMINALS.contains(&program.as_str());
        return Traits {
            truecolor: !limited
                && (rich || says_truecolor || TRUECOLOR_ONLY_TERMINALS.contains(&program.as_str())),
            rich_symbols: rich,
        };
    }
    let marked_rich = RICH_MARKERS.iter().any(|name| env(name).is_some())
        || env("LC_TERMINAL").is_some_and(|value| value == "iTerm2")
        || term.contains("ghostty")
        || term.contains("kitty");
    Traits {
        truecolor: marked_rich || says_truecolor,
        rich_symbols: marked_rich,
    }
}

pub fn to_palette_256(color: Color) -> Color {
    let Color::Rgb(r, g, b) = color else {
        return color;
    };
    let (cube_index, cube_rgb) = nearest_cube(r, g, b);
    let (gray_index, gray_rgb) = nearest_gray(r, g, b);
    if distance((r, g, b), gray_rgb) < distance((r, g, b), cube_rgb) {
        Color::Indexed(gray_index)
    } else {
        Color::Indexed(cube_index)
    }
}

fn nearest_level(value: u8) -> usize {
    CUBE_LEVELS
        .iter()
        .enumerate()
        .min_by_key(|(_, level)| level.abs_diff(value))
        .map(|(at, _)| at)
        .unwrap_or_default()
}

fn nearest_cube(r: u8, g: u8, b: u8) -> (u8, (u8, u8, u8)) {
    let (ri, gi, bi) = (nearest_level(r), nearest_level(g), nearest_level(b));
    let index = CUBE_START + (36 * ri + 6 * gi + bi) as u8;
    (index, (CUBE_LEVELS[ri], CUBE_LEVELS[gi], CUBE_LEVELS[bi]))
}

fn nearest_gray(r: u8, g: u8, b: u8) -> (u8, (u8, u8, u8)) {
    let average = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    let step = (0..GRAY_STEPS)
        .min_by_key(|step| (8 + 10 * u16::from(*step)).abs_diff(average))
        .unwrap_or_default();
    let level = 8 + 10 * step;
    (GRAY_START + step, (level, level, level))
}

fn distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    let channel = |x: u8, y: u8| u32::from(x.abs_diff(y)).pow(2);
    channel(a.0, b.0) + channel(a.1, b.1) + channel(a.2, b.2)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use ratatui::layout::Rect;
    use ratatui::style::Style;

    use super::*;

    fn traits(pairs: &[(&str, &str)]) -> Traits {
        let env: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        traits_from(|name| env.get(name).cloned())
    }

    const RICH: Traits = Traits {
        truecolor: true,
        rich_symbols: true,
    };
    const LIMITED: Traits = Traits {
        truecolor: false,
        rich_symbols: false,
    };

    #[test]
    fn ghostty_iterm_and_wezterm_are_rich() {
        for program in ["ghostty", "iTerm.app", "WezTerm"] {
            assert_eq!(traits(&[("TERM_PROGRAM", program)]), RICH, "{program}");
        }
    }

    #[test]
    fn apple_terminal_gets_256_colours_and_plain_symbols() {
        let apple = traits(&[
            ("TERM_PROGRAM", "Apple_Terminal"),
            ("COLORTERM", "truecolor"),
        ]);
        assert_eq!(apple, LIMITED);
    }

    #[test]
    fn vscode_has_truecolor_but_plain_symbols() {
        let vscode = traits(&[("TERM_PROGRAM", "vscode")]);
        assert!(vscode.truecolor);
        assert!(!vscode.rich_symbols);
    }

    #[test]
    fn inside_tmux_the_outer_terminal_markers_decide() {
        assert_eq!(
            traits(&[("TERM_PROGRAM", "tmux"), ("GHOSTTY_RESOURCES_DIR", "/x")]),
            RICH
        );
        assert_eq!(
            traits(&[("TERM_PROGRAM", "tmux"), ("LC_TERMINAL", "iTerm2")]),
            RICH
        );
        assert_eq!(traits(&[("TERM_PROGRAM", "tmux")]), LIMITED);
        let colour_only = traits(&[("TERM_PROGRAM", "tmux"), ("COLORTERM", "truecolor")]);
        assert!(colour_only.truecolor);
        assert!(!colour_only.rich_symbols);
    }

    #[test]
    fn settings_override_what_was_detected() {
        let forced = TerminalConfig {
            colors: ColorMode::TrueColor,
            symbols: SymbolMode::Rich,
        };
        assert_eq!(
            Look::from_traits(&forced, LIMITED),
            Look {
                truecolor: true,
                plain_symbols: false
            }
        );
        let plain = TerminalConfig {
            colors: ColorMode::Palette256,
            symbols: SymbolMode::Plain,
        };
        assert_eq!(
            Look::from_traits(&plain, RICH),
            Look {
                truecolor: false,
                plain_symbols: true
            }
        );
    }

    #[test]
    fn rgb_maps_to_the_nearest_256_colour() {
        assert_eq!(to_palette_256(Color::Rgb(0, 0, 0)), Color::Indexed(16));
        assert_eq!(
            to_palette_256(Color::Rgb(255, 255, 255)),
            Color::Indexed(231)
        );
        assert_eq!(to_palette_256(Color::Rgb(255, 0, 0)), Color::Indexed(196));
        assert_eq!(
            to_palette_256(Color::Rgb(128, 128, 128)),
            Color::Indexed(244)
        );
        assert_eq!(
            to_palette_256(Color::Rgb(0xff, 0x4d, 0x6d)),
            Color::Indexed(203)
        );
        assert_eq!(to_palette_256(Color::Indexed(3)), Color::Indexed(3));
    }

    #[test]
    fn finish_paints_the_background_and_swaps_colours_and_symbols() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 6, 1));
        buffer.set_string(0, 0, "🪷 ✓", Style::new().fg(Color::Rgb(255, 0, 0)));
        let look = Look {
            truecolor: false,
            plain_symbols: true,
        };
        look.finish(&mut buffer);
        let text: String = buffer.content.iter().map(|c| c.symbol()).collect();
        assert_eq!(text, "♦  √  ");
        assert_eq!(buffer.content[0].fg, Color::Indexed(196));
        assert!(
            buffer
                .content
                .iter()
                .all(|c| matches!(c.bg, Color::Indexed(_)))
        );
    }

    #[test]
    fn the_space_left_by_a_wide_symbol_keeps_the_label_background() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 5, 1));
        let label = Style::new()
            .fg(palette::INK)
            .bg(Color::Rgb(0xff, 0x4d, 0x6d));
        buffer.set_string(0, 0, "🪷 P", label);
        let look = Look {
            truecolor: true,
            plain_symbols: true,
        };
        look.finish(&mut buffer);
        assert_eq!(buffer.content[1].symbol(), " ");
        assert_eq!(buffer.content[1].bg, Color::Rgb(0xff, 0x4d, 0x6d));
        assert_eq!(buffer.content[4].bg, palette::BG);
    }

    #[test]
    fn a_rich_truecolor_terminal_only_gets_the_background() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 3, 1));
        buffer.set_string(0, 0, "🪷", Style::new());
        let look = Look {
            truecolor: true,
            plain_symbols: false,
        };
        look.finish(&mut buffer);
        assert_eq!(buffer.content[0].symbol(), "🪷");
        assert_eq!(buffer.content[0].bg, palette::BG);
        assert_eq!(buffer.content[0].fg, palette::TEXT);
    }
}
