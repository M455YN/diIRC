//! The colours: the Windows 11 look of the Tauri client (`src/index.css`), in a dark, a light and a black version.

use std::sync::atomic::{AtomicU8, Ordering};

use iced::{color, Color};

pub struct Palette {
    /// The bar with the servers.
    pub rail: Color,
    /// The panels at the sides of the chat.
    pub side: Color,
    pub chat: Color,
    pub dialog: Color,
    /// Framed groups inside of something else.
    pub card: Color,
    /// Fields and lists of values.
    pub input: Color,
    pub code: Color,
    /// Menus and labels above everything else.
    pub menu: Color,
    /// Lines between the parts of the window.
    pub edge: Color,
    /// Frames of controls and what is chosen on a list.
    pub line: Color,
    /// What is under the pointer, and marks that have to be seen.
    pub solid: Color,
    pub round: Color,
    /// Texts, from the strongest.
    pub title: Color,
    pub strong: Color,
    pub body: Color,
    pub muted: Color,
    pub faint: Color,
    pub link: Color,
    pub online: Color,
    pub warning: Color,
    pub code_text: Color,
    pub mention: Color,
    /// The colour of Windows for what is turned on or in use, and of what is drawn on it.
    pub accent: Color,
    pub on_accent: Color,
    /// The frame of a switch that is off.
    pub outline: Color,
    pub scroller: Color,
    /// Lights up what is under the pointer.
    pub overlay: Color,
}

const DARK: Palette = Palette {
    rail: color!(0x1c1c1c),
    side: color!(0x272727),
    chat: color!(0x202020),
    dialog: color!(0x202020),
    card: color!(0x2b2b2b),
    input: color!(0x1c1c1c),
    code: color!(0x1a1a1a),
    menu: color!(0x2c2c2c),
    edge: color!(0x333333),
    line: color!(0x3d3d3d),
    solid: color!(0x4d4d4d),
    round: color!(0x3a3a3a),
    title: color!(0xf4f4f5),
    strong: color!(0xe4e4e7),
    body: color!(0xd4d4d8),
    muted: color!(0xa6a6a6),
    faint: color!(0x858585),
    link: color!(0x818cf8),
    online: color!(0x34d399),
    warning: color!(0xfbbf24),
    code_text: color!(0xfb7185),
    mention: color!(0xfde68a),
    accent: color!(0x60cdff),
    on_accent: color!(0x1a1a1a),
    outline: color!(0xb0b0b0),
    scroller: color!(0xdddddd, 0.53),
    overlay: color!(0xffffff, 0.03),
};

const OLED: Palette = Palette {
    rail: Color::BLACK,
    side: Color::BLACK,
    chat: Color::BLACK,
    dialog: color!(0x0a0a0a),
    card: color!(0x121212),
    input: Color::BLACK,
    code: color!(0x0d0d0d),
    menu: color!(0x141414),
    edge: color!(0x222222),
    line: color!(0x2e2e2e),
    solid: color!(0x404040),
    round: color!(0x262626),
    overlay: color!(0xffffff, 0.05),
    ..DARK
};

const LIGHT: Palette = Palette {
    rail: color!(0xeaeaea),
    side: color!(0xf3f3f3),
    chat: Color::WHITE,
    dialog: color!(0xf3f3f3),
    card: color!(0xfbfbfb),
    input: Color::WHITE,
    code: color!(0xf3f3f3),
    menu: color!(0xfcfcfc),
    edge: color!(0xe3e3e3),
    line: color!(0xd6d6d6),
    solid: color!(0xc4c4c4),
    round: color!(0xdcdcdc),
    title: color!(0x1b1b1b),
    strong: color!(0x27272a),
    body: color!(0x3f3f46),
    muted: color!(0x616161),
    faint: color!(0x757575),
    link: color!(0x4f46e5),
    online: color!(0x047857),
    warning: color!(0x9f4a08),
    code_text: color!(0xbe123c),
    mention: color!(0x78350f),
    accent: color!(0x0067c0),
    on_accent: Color::WHITE,
    outline: color!(0x666666),
    scroller: color!(0x777777, 0.87),
    overlay: color!(0x000000, 0.04),
};

const ALL: [&Palette; 3] = [&DARK, &LIGHT, &OLED];
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// The colours in use.
pub fn colors() -> &'static Palette {
    ALL[usize::from(CURRENT.load(Ordering::Relaxed))]
}

pub fn use_colors(light: bool, black: bool) {
    CURRENT.store(if light { 1 } else { u8::from(black) * 2 }, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_can_be_read_on_every_background() {
        let luminance = |color: Color| {
            let [r, g, b, _] = color.into_linear();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        for palette in ALL {
            let contrast = |a, b| {
                let (a, b) = (luminance(a), luminance(b));
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            for back in [palette.rail, palette.side, palette.chat, palette.dialog, palette.card, palette.input, palette.menu, palette.code]
            {
                for text in [
                    palette.title,
                    palette.strong,
                    palette.body,
                    palette.muted,
                    palette.link,
                    palette.online,
                    palette.warning,
                    palette.code_text,
                ] {
                    assert!(contrast(back, text) >= 4.4, "{text:?} on {back:?}: {}", contrast(back, text));
                }
                assert!(contrast(back, palette.faint) >= 3.0);
            }
            assert!(contrast(palette.accent, palette.on_accent) >= 4.5);
        }
    }
}
