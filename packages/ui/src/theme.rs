//! Themes. A theme is a set of CSS custom properties applied to the app root;
//! switch themes by updating the Dioxus `Signal<Theme>`.
//!
//! Three built-ins matching prototype v3: Aurora (default), Midnight (its dark
//! version), and Bloom. Meaningful fills (`--p`, `--f`, `--o`, `--l`) keep the
//! prototype's vibrant hues (>= 3:1 contrast) while text tokens (`--p-text`,
//! `--f-text`, `--o-text`, `--l-text`) are tuned separately so every text role
//! meets WCAG AA (>= 4.5:1) on background, card and soft surfaces.

use menstrual_core::model::Flow;

/// A theme's colour tokens — the single source of truth. Both [`css`](Theme::css)
/// and the QR-colour helper derive from one `Palette`, so the app chrome and
/// the peer-id QR never drift apart.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Page background (`--bg`).
    pub bg: &'static str,
    /// Soft surface (`--soft` / legacy `--bg2` & `--card2`).
    pub bg2: &'static str,
    /// Primary text (`--fg`).
    pub fg: &'static str,
    /// Secondary text (`--mu` / legacy `--muted`).
    pub muted: &'static str,
    /// Accent as text, focus ring or line on a light surface (`--ac`), >= 4.5:1.
    pub accent: &'static str,
    /// Accent as a filled surface under `--on` text (`--ac-fill`), lighter than `--ac`.
    pub accent_fill: &'static str,
    /// Fertile / ovulation fill colour (`--o` / legacy `--accent-2` & `--ovulation`):
    /// clear teal in Aurora/Midnight, botanical green in Bloom.
    pub accent_2: &'static str,
    /// Solid surface (`--solid` / legacy `--card`).
    pub card: &'static str,
    /// Soft surface alias (`--card2`).
    pub card2: &'static str,
    /// Hairlines / separators (`--ln` / legacy `--card-border`).
    pub card_border: &'static str,
    /// Today marker ring (`--today`).
    pub today: &'static str,
    /// Fertile text colour (`--o-text` / legacy `--fertile`), >= 4.5:1 on all surfaces.
    pub fertile: &'static str,
    /// Period text colour (`--p-text` / legacy `--period`), >= 4.5:1 on all surfaces.
    pub period: &'static str,
    /// Prototype v3 fill tokens (>= 3:1 non-text contrast).
    pub period_fill: &'static str,
    pub period_on: &'static str,
    pub follicular_fill: &'static str,
    pub follicular_text: &'static str,
    pub fertile_fill: &'static str,
    pub luteal_fill: &'static str,
    pub luteal_text: &'static str,
    /// Corner radius (`--r` / `--radius`).
    pub radius: &'static str,
    /// Shadow colour (`--shadow`).
    pub shadow: &'static str,
    /// Gradient start (`--g1` / `--accent-g1`).
    pub accent_g1: &'static str,
    /// Gradient end (`--g2` / `--accent-g2`).
    pub accent_g2: &'static str,
    /// Text/icon colour on the accent gradient (`--on` / `--on-accent`).
    pub on_accent: &'static str,
    /// Ovulation fill (`--ovulation`).
    pub ovulation: &'static str,
    /// Luteal fill (`--luteal`).
    pub luteal: &'static str,
    /// Translucent modal/backdrop wash (`--backdrop`).
    pub backdrop: &'static str,
    /// Native-form-ui scheme (`"light"` / `"dark"`).
    pub color_scheme: &'static str,
}

/// A theme: which [`Palette`] to paint with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Aurora,
    Bloom,
    Midnight,
}

/// How the appearance setting resolves to an effective theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Appearance {
    /// The chip chosen by the user (`Aurora`, `Bloom`, or `Midnight`).
    pub selected: Theme,
    /// Follow the device's dark setting by switching to Midnight.
    pub use_system_dark: bool,
    /// Current device dark-mode flag (updated while the app is open).
    pub system_dark: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            selected: Theme::Aurora,
            use_system_dark: true,
            system_dark: false,
        }
    }
}

impl Appearance {
    /// Effective theme after applying the dark-mode rule. Choosing Midnight
    /// directly always shows Midnight; otherwise Midnight is used only when
    /// the switch is on and the device is dark.
    pub fn effective(&self) -> Theme {
        resolve_theme(self.selected, self.use_system_dark, self.system_dark)
    }

    /// Choose a style. `always` (a double tap) also stops Midnight from taking
    /// over on a dark device. Midnight itself leaves that switch as it is.
    pub fn select(&mut self, theme: Theme, always: bool) {
        self.selected = theme;
        if always && theme != Theme::Midnight {
            self.use_system_dark = false;
        }
    }

    /// Dark or light whatever the device says; `None` while the theme follows
    /// the device.
    #[cfg_attr(not(target_os = "ios"), allow(dead_code))]
    pub fn fixed_dark(&self) -> Option<bool> {
        if self.midnight_selected() {
            Some(true)
        } else if self.use_system_dark {
            None
        } else {
            Some(false)
        }
    }

    /// True when the user picked Midnight directly (the switch is disabled).
    pub fn midnight_selected(&self) -> bool {
        self.selected == Theme::Midnight
    }
}

/// Resolve the effective theme from the chosen style + dark-mode switch.
pub fn resolve_theme(selected: Theme, use_system_dark: bool, system_dark: bool) -> Theme {
    if selected == Theme::Midnight || (use_system_dark && system_dark) {
        Theme::Midnight
    } else {
        selected
    }
}

impl Theme {
    /// All selectable styles, in menu order: Aurora, Bloom, Midnight.
    #[cfg(test)]
    pub const ALL: [Theme; 3] = [Theme::Aurora, Theme::Bloom, Theme::Midnight];

    /// Stable id used as the `data-s` attribute and persisted option value.
    pub fn id(&self) -> &'static str {
        match self {
            Theme::Aurora => "aurora",
            Theme::Bloom => "bloom",
            Theme::Midnight => "midnight",
        }
    }

    /// Map a persisted theme id to one of the three styles. Unknown or empty
    /// values fall back to Aurora.
    pub fn from_saved(value: &str) -> Theme {
        match value.trim() {
            "aurora" => Theme::Aurora,
            "bloom" => Theme::Bloom,
            "midnight" => Theme::Midnight,
            _ => Theme::Aurora,
        }
    }

    /// Colours of the style picker tile: the style's own highlight gradient.
    /// Midnight shows its dark surface instead of its pale highlight.
    pub fn tile_gradient(&self) -> String {
        let p = self.palette();
        match self {
            Theme::Midnight => "#1c1930,#4c3f86".to_string(),
            _ => format!("{},{}", p.accent_g1, p.accent_g2),
        }
    }

    /// The colour tokens for this theme.
    fn palette(&self) -> Palette {
        match self {
            Theme::Aurora => Palette {
                bg: "#f5f1ff",
                bg2: "#e9e0fd",
                fg: "#1c1433",
                muted: "#5d5474",
                accent: "#6d28d9",
                accent_fill: "#8348df",
                accent_2: "#0b7f76",
                card: "#ffffff",
                card2: "#e9e0fd",
                card_border: "rgba(76,40,150,0.14)",
                today: "#6d28d9",
                // Separate text vs fill: fertile fill is clear teal (#0b7f76),
                // text token (#086961) clears 4.5:1 on bg, solid and soft.
                fertile: "#086961",
                period: "#be123c",
                period_fill: "#e11d48",
                period_on: "#ffffff",
                follicular_fill: "#c26a06",
                follicular_text: "#924f04",
                fertile_fill: "#0b7f76",
                luteal_fill: "#7c3aed",
                luteal_text: "#6d28d9",
                radius: "26px",
                shadow: "rgba(76,40,150,0.16)",
                accent_g1: "#8348df",
                accent_g2: "#c83b75",
                on_accent: "#ffffff",
                ovulation: "#0b7f76",
                luteal: "#7c3aed",
                backdrop: "rgba(12,4,28,0.55)",
                color_scheme: "light",
            },
            Theme::Bloom => Palette {
                bg: "#fff6ee",
                bg2: "#fde3d6",
                fg: "#3b1f1b",
                muted: "#765249",
                accent: "#b3263f",
                accent_fill: "#be475c",
                accent_2: "#43775a",
                card: "#fffdf9",
                card2: "#fde3d6",
                card_border: "rgba(140,60,30,0.16)",
                today: "#b3263f",
                // Fertile fill is clear green (#43775a); text token (#356249)
                // clears 4.5:1 on bg, solid and soft.
                fertile: "#356249",
                period: "#b81e3b",
                period_fill: "#d02846",
                period_on: "#ffffff",
                follicular_fill: "#b96a00",
                follicular_text: "#8f5100",
                fertile_fill: "#43775a",
                luteal_fill: "#8a5299",
                luteal_text: "#8a5299",
                radius: "30px",
                shadow: "rgba(140,60,30,0.16)",
                accent_g1: "#c83659",
                accent_g2: "#bf5724",
                on_accent: "#ffffff",
                ovulation: "#43775a",
                luteal: "#8a5299",
                backdrop: "rgba(40,14,10,0.52)",
                color_scheme: "light",
            },
            Theme::Midnight => Palette {
                bg: "#0d0b18",
                bg2: "#332c55",
                fg: "#f5f2ff",
                muted: "#b5afcb",
                accent: "#c4b5fd",
                accent_fill: "#c4b5fd",
                accent_2: "#2dd4bf",
                card: "#1c1930",
                card2: "#332c55",
                card_border: "rgba(200,190,255,0.16)",
                today: "#c4b5fd",
                fertile: "#2dd4bf",
                period: "#fb7185",
                period_fill: "#fb7185",
                period_on: "#1c1930",
                follicular_fill: "#fbbf24",
                follicular_text: "#fbbf24",
                fertile_fill: "#2dd4bf",
                luteal_fill: "#a78bfa",
                luteal_text: "#a78bfa",
                radius: "22px",
                shadow: "rgba(0,0,0,0.50)",
                accent_g1: "#c4b5fd",
                accent_g2: "#f9a8d4",
                on_accent: "#190f2e",
                ovulation: "#2dd4bf",
                luteal: "#a78bfa",
                backdrop: "rgba(5,4,12,0.68)",
                color_scheme: "dark",
            },
        }
    }

    /// CSS custom properties for this theme, emitting both prototype v3 tokens
    /// and legacy aliases so existing Stage B panels match automatically.
    pub fn css(&self) -> String {
        let p = self.palette();
        format!(
            "--bg:{}; --bg2:{}; --fg:{}; --muted:{}; --mu:{}; --accent:{}; --ac:{}; --ac-fill:{}; --accent-2:{}; --ovulation:{}; --luteal:{}; --card:{}; --solid:{}; --card2:{}; --soft:{}; --card-border:{}; --ln:{}; --today:{}; --fertile:{}; --period:{}; --p:{}; --f:{}; --o:{}; --l:{}; --p-text:{}; --f-text:{}; --o-text:{}; --l-text:{}; --p-on:{}; --on-accent:{}; --on:{}; --backdrop:{}; --radius:{}; --r:{}; --shadow:{}; --accent-g1:{}; --g1:{}; --accent-g2:{}; --g2:{}; color-scheme:{};",
            p.bg, p.bg2, p.fg, p.muted, p.muted, p.accent, p.accent, p.accent_fill, p.accent_2, p.ovulation,
            p.luteal, p.card, p.card, p.card2, p.card2, p.card_border, p.card_border, p.today,
            p.fertile, p.period, p.period_fill, p.follicular_fill, p.fertile_fill, p.luteal_fill,
            p.period, p.follicular_text, p.fertile, p.luteal_text, p.period_on, p.on_accent,
            p.on_accent, p.backdrop, p.radius, p.radius, p.shadow, p.accent_g1, p.accent_g1,
            p.accent_g2, p.accent_g2, p.color_scheme
        )
    }

    /// System-bar paint for Android (`system_bars_android::apply`).
    #[allow(dead_code)]
    pub(crate) fn system_bars(&self) -> (i32, bool) {
        let p = self.palette();
        let [r, g, b] = hex_to_rgb(p.bg).unwrap_or([0x0d, 0x0b, 0x18]);
        let argb = 0xFF00_0000u32 | ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
        (argb as i32, p.color_scheme == "light")
    }

    /// QR-code colours for the peer id: `(module, field)`, derived from the
    /// active theme's accent and surface.
    pub fn qr_colors(&self) -> (String, String) {
        qr_palette(self.palette())
    }

    /// The raw hex for a semantic token name.
    #[allow(dead_code)]
    pub fn token(&self, name: &str) -> &'static str {
        let p = self.palette();
        match name {
            "period" | "p-text" => p.period,
            "period_fill" | "p" => p.period_fill,
            "fertile" | "o-text" => p.fertile,
            "fertile_fill" | "ovulation" | "accent_2" | "o" => p.fertile_fill,
            "follicular" | "f" => p.follicular_fill,
            "follicular_text" | "f-text" => p.follicular_text,
            "luteal" | "logged" | "l" => p.luteal_fill,
            "luteal_text" | "l-text" => p.luteal_text,
            "today" => p.today,
            "accent" => p.accent,
            "muted" => p.muted,
            "card_border" => p.card_border,
            "bg2" => p.bg2,
            "card2" => p.card2,
            "shadow" => p.shadow,
            "accent-g1" => p.accent_g1,
            "accent-g2" => p.accent_g2,
            "on_accent" | "on-accent" => p.on_accent,
            "backdrop" => p.backdrop,
            _ => p.muted,
        }
    }

    /// A theme token as an `rgba()` wash at the given alpha (0.0–1.0).
    #[allow(dead_code)]
    pub fn tint(&self, name: &str, alpha: f32) -> String {
        let hex = self.token(name);
        match hex_to_rgb(hex) {
            Some([r, g, b]) => format!("rgba({r},{g},{b},{alpha})"),
            None => format!("rgba(128,128,128,{alpha})"),
        }
    }

    /// Bleeding-intensity colour as `#rrggbbaa`.
    #[allow(dead_code)]
    pub fn flow_color(&self, flow: Flow) -> String {
        let hex = self.palette().period_fill;
        let alpha = match flow {
            Flow::None => "00",
            Flow::Spotting => "33",
            Flow::Light => "66",
            Flow::Moderate => "99",
            Flow::Heavy => "cc",
            Flow::VeryHeavy => "ff",
        };
        format!("#{}{}", &hex[1..], alpha)
    }
}

/// WCAG relative luminance of an sRGB triple.
fn luminance_rgb([r, g, b]: [u8; 3]) -> f64 {
    let chan = |c: u8| -> f64 {
        let c = (c as f64 / 255.0).clamp(0.0, 1.0);
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * chan(r) + 0.7152 * chan(g) + 0.0722 * chan(b)
}

/// WCAG contrast ratio between two sRGB triples.
fn contrast_rgb(a: [u8; 3], b: [u8; 3]) -> f64 {
    let la = luminance_rgb(a);
    let lb = luminance_rgb(b);
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Parse `#rrggbb` into its three channels.
fn hex_to_rgb(hex: &str) -> Option<[u8; 3]> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let byte = |s: &str| u8::from_str_radix(s, 16).ok();
    Some([byte(&h[0..2])?, byte(&h[2..4])?, byte(&h[4..6])?])
}

/// Darken an RGB triple by `factor` (1 = unchanged) and re-emit as `#rrggbb`.
fn darken(rgb: [u8; 3], factor: f64) -> String {
    let ch = |c: u8| {
        let v = (c as f64 * factor).round() as u8;
        format!("{v:02x}")
    };
    format!("#{}{}{}", ch(rgb[0]), ch(rgb[1]), ch(rgb[2]))
}

/// Derive scan-safe QR colours from a theme's palette (>= 7:1 contrast).
fn qr_palette(p: Palette) -> (String, String) {
    let accent = hex_to_rgb(p.accent).unwrap_or([0x6d, 0x28, 0xd9]);
    let field = if p.color_scheme == "dark" { p.fg } else { p.card };
    let field_rgb = hex_to_rgb(field).unwrap_or([0xff, 0xff, 0xff]);
    let mut factor = 0.4;
    let mut module = darken(accent, factor);
    while contrast_rgb(
        hex_to_rgb(&module).unwrap_or([0x00, 0x00, 0x00]),
        field_rgb,
    ) < 7.0
        && factor > 0.05
    {
        factor -= 0.05;
        module = darken(accent, factor);
    }
    (module, field.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_and_ids_are_the_three_styles() {
        assert_eq!(Theme::default(), Theme::Aurora);
        assert_eq!(Theme::ALL, [Theme::Aurora, Theme::Bloom, Theme::Midnight]);
        assert_eq!(Theme::Aurora.id(), "aurora");
        assert_eq!(Theme::Bloom.id(), "bloom");
        assert_eq!(Theme::Midnight.id(), "midnight");
    }

    #[test]
    fn saved_themes_are_exactly_the_three_styles() {
        assert_eq!(Theme::from_saved("aurora"), Theme::Aurora);
        assert_eq!(Theme::from_saved("bloom"), Theme::Bloom);
        assert_eq!(Theme::from_saved("midnight"), Theme::Midnight);
        assert_eq!(Theme::from_saved("unknown"), Theme::Aurora);
        assert_eq!(Theme::from_saved(""), Theme::Aurora);
    }

    #[test]
    fn appearance_resolves_system_dark_and_direct_midnight() {
        assert_eq!(resolve_theme(Theme::Aurora, true, false), Theme::Aurora);
        assert_eq!(resolve_theme(Theme::Aurora, true, true), Theme::Midnight);
        assert_eq!(resolve_theme(Theme::Aurora, false, true), Theme::Aurora);
        assert_eq!(resolve_theme(Theme::Bloom, true, true), Theme::Midnight);
        assert_eq!(resolve_theme(Theme::Bloom, false, true), Theme::Bloom);
        assert_eq!(resolve_theme(Theme::Midnight, false, false), Theme::Midnight);
        assert_eq!(resolve_theme(Theme::Midnight, true, false), Theme::Midnight);

        let default = Appearance::default();
        assert_eq!(default.selected, Theme::Aurora);
        assert!(default.use_system_dark);
    }

    #[test]
    fn only_a_theme_that_follows_the_device_leaves_the_window_free() {
        let mut look = Appearance::default();
        assert_eq!(look.fixed_dark(), None);
        look.select(Theme::Midnight, false);
        assert_eq!(look.fixed_dark(), Some(true));
        look.select(Theme::Bloom, false);
        assert_eq!(look.fixed_dark(), None);
        look.select(Theme::Bloom, true);
        assert_eq!(look.fixed_dark(), Some(false));
    }

    #[test]
    fn double_tap_uses_the_style_on_a_dark_device_too() {
        let mut app = Appearance { system_dark: true, ..Appearance::default() };
        app.select(Theme::Bloom, false);
        assert_eq!((app.effective(), app.use_system_dark), (Theme::Midnight, true));
        app.select(Theme::Bloom, true);
        assert_eq!((app.effective(), app.use_system_dark), (Theme::Bloom, false));

        let mut app = Appearance::default();
        app.select(Theme::Midnight, true);
        assert_eq!((app.effective(), app.use_system_dark), (Theme::Midnight, true));
    }

    #[test]
    fn palette_tokens_follow_prototype_v3_with_distinct_fertile_teal_and_green() {
        let a = Theme::Aurora.palette();
        assert_eq!((a.bg, a.card, a.card2, a.fg, a.muted), ("#f5f1ff", "#ffffff", "#e9e0fd", "#1c1433", "#5d5474"));
        assert_eq!((a.period_fill, a.follicular_fill, a.fertile_fill, a.luteal_fill), ("#e11d48", "#c26a06", "#0b7f76", "#7c3aed"));
        assert_ne!(a.fertile_fill, a.follicular_fill);
        let b = Theme::Bloom.palette();
        assert_eq!((b.bg, b.card, b.card2, b.fg, b.muted), ("#fff6ee", "#fffdf9", "#fde3d6", "#3b1f1b", "#765249"));
        assert_eq!((b.period_fill, b.follicular_fill, b.fertile_fill, b.luteal_fill), ("#d02846", "#b96a00", "#43775a", "#8a5299"));
        let m = Theme::Midnight.palette();
        assert_eq!((m.bg, m.card, m.card2, m.fg, m.muted), ("#0d0b18", "#1c1930", "#332c55", "#f5f2ff", "#b5afcb"));
        assert_eq!((m.period_fill, m.follicular_fill, m.fertile_fill, m.luteal_fill), ("#fb7185", "#fbbf24", "#2dd4bf", "#a78bfa"));
    }

    #[test]
    fn css_emits_style_tokens_and_color_scheme() {
        for theme in Theme::ALL {
            let css = theme.css();
            for needle in [
                "--bg:", "--fg:", "--mu:", "--ac:", "--ac-fill:", "--solid:", "--soft:",
                "--ln:", "--p:", "--f:", "--o:", "--l:",
                "--p-text:", "--f-text:", "--o-text:", "--l-text:",
                "--on:", "--r:", "color-scheme:",
            ] {
                assert!(css.contains(needle), "{} css missed {needle}", theme.id());
            }
        }
    }

    #[test]
    fn system_bars_follow_theme() {
        for theme in Theme::ALL {
            let (argb, dark_icons) = theme.system_bars();
            assert_eq!(argb as u32 & 0xFF00_0000, 0xFF00_0000);
            let p = theme.palette();
            assert_eq!(dark_icons, p.color_scheme == "light");
        }
    }

    #[test]
    fn qr_modules_scan_on_their_themed_field() {
        for theme in Theme::ALL {
            let (module, field) = theme.qr_colors();
            let contrast = contrast_rgb(
                hex_to_rgb(&module).unwrap(),
                hex_to_rgb(&field).unwrap(),
            );
            assert!(contrast >= 7.0, "{} contrast {contrast:.2} < 7", theme.id());
        }
    }

    /// Every text token stays at WCAG AA (>= 4.5:1) and every meaningful shape/fill
    /// token stays at >= 3.0:1 across all three styles and all three surfaces.
    #[test]
    fn all_text_and_shape_tokens_meet_wcag_in_every_theme() {
        let mut failures: Vec<String> = Vec::new();
        for theme in Theme::ALL {
            let p = theme.palette();
            let surfaces = [
                ("background", hex_to_rgb(p.bg).unwrap()),
                ("solid surface", hex_to_rgb(p.card).unwrap()),
                ("soft surface", hex_to_rgb(p.card2).unwrap()),
            ];
            let text_tokens = [
                ("fg", p.fg),
                ("muted", p.muted),
                ("accent", p.accent),
                ("period_text", p.period),
                ("follicular_text", p.follicular_text),
                ("fertile_text", p.fertile),
                ("luteal_text", p.luteal_text),
            ];
            for (tok, hex) in text_tokens {
                let fg = hex_to_rgb(hex).unwrap();
                for (sname, bg) in surfaces {
                    let ratio = contrast_rgb(fg, bg);
                    if ratio < 4.5 {
                        failures.push(format!("{} text {tok} ({hex}) on {sname}: {ratio:.2}:1 < 4.5", theme.id()));
                    }
                }
            }
            // Text on filled controls: the flat fill and every step of the gradient.
            let on_accent = hex_to_rgb(p.on_accent).unwrap();
            let (g1, g2) = (hex_to_rgb(p.accent_g1).unwrap(), hex_to_rgb(p.accent_g2).unwrap());
            let mut fills = vec![("accent_fill".to_string(), hex_to_rgb(p.accent_fill).unwrap())];
            for step in 0..=20u16 {
                let mix = |i: usize| ((g1[i] as u16 * (20 - step) + g2[i] as u16 * step) / 20) as u8;
                fills.push((format!("gradient {}%", step * 5), [mix(0), mix(1), mix(2)]));
            }
            for (name, bg) in fills {
                let ratio = contrast_rgb(on_accent, bg);
                if ratio < 4.5 {
                    failures.push(format!("{} on_accent/{name}: {ratio:.2}:1 < 4.5", theme.id()));
                }
            }
            let period_pill_ratio = contrast_rgb(
                hex_to_rgb(p.period_on).unwrap(),
                hex_to_rgb(p.period_fill).unwrap(),
            );
            if period_pill_ratio < 4.5 {
                failures.push(format!("{} period pill text: {period_pill_ratio:.2}:1 < 4.5", theme.id()));
            }
            // Meaningful graphical/shape fills >= 3.0:1.
            let fill_tokens = [
                ("period_fill", p.period_fill),
                ("follicular_fill", p.follicular_fill),
                ("fertile_fill", p.fertile_fill),
                ("luteal_fill", p.luteal_fill),
            ];
            for (tok, hex) in fill_tokens {
                let fill = hex_to_rgb(hex).unwrap();
                for (sname, bg) in surfaces {
                    let ratio = contrast_rgb(fill, bg);
                    if ratio < 3.0 {
                        failures.push(format!("{} fill {tok} ({hex}) on {sname}: {ratio:.2}:1 < 3.0", theme.id()));
                    }
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} contrast failures: {failures:#?}",
            failures.len()
        );
    }
}
