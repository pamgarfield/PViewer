//! Keyboard map (counterpart of `RootGrid_KeyDown`), case by case and in the same order, so the
//! first matching row wins exactly as in the legacy `switch`.
//!
//! Keys are matched by what they produce rather than by virtual-key code: letters
//! case-insensitively, `=`/`+` for VK_OEM_PLUS and numpad Add, `-`/`_` for VK_OEM_MINUS and
//! numpad Subtract, `0`/`1` for the digit keys.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Escape,
    Enter,
    F2,
    F11,
    Left,
    Right,
    Up,
    Down,
    Space,
    PageUp,
    PageDown,
    Backspace,
    Home,
    End,
    Delete,
    /// A printable character, lower-cased for letters.
    Char(char),
}

impl Key {
    /// A printable key; letters are folded to lower case (Shift is a separate flag).
    pub fn char(c: char) -> Key {
        if c == ' ' { Key::Space } else { Key::Char(c.to_lowercase().next().unwrap_or(c)) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyInput {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl KeyInput {
    pub fn plain(key: Key) -> Self {
        KeyInput { key, ctrl: false, shift: false, alt: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyContext {
    pub crop_mode: bool,
    pub settings_visible: bool,
    pub full_screen: bool,
    pub slideshow_running: bool,
    /// `/fs_exit_on_esc` (`FullScreenExitOnEsc`): Esc in full screen closes the window.
    pub exit_on_esc: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrow {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open,
    SaveAs,
    SaveLossless,
    Copy,
    Crop,
    ApplyCrop,
    CancelCrop,
    NudgeCrop { arrow: Arrow, ctrl: bool, shift: bool },
    ToggleMcuSnap,
    SwapCropAspect,
    ResetCrop,
    RotateLeft,
    RotateRight,
    Resize,
    FlipHorizontal,
    FlipVertical,
    Undo,
    Redo,
    Grayscale,
    AutoAdjust,
    Fit,
    ActualSize,
    ZoomIn,
    ZoomOut,
    Next,
    Previous,
    First,
    Last,
    NextFrame,
    PrevFrame,
    Delete,
    Rename,
    ToggleInfo,
    ToggleThumbnails,
    ToggleSlideshow,
    StopSlideshow,
    Batch,
    Print,
    ToggleFullScreen,
    ExitFullScreen,
    CloseWindow,
    CloseSettings,
}

/// The action for a key press, or `None` when the legacy handler left the key unhandled.
pub fn map_key(input: &KeyInput, ctx: &KeyContext) -> Option<Action> {
    use Action as A;
    let KeyInput { key, ctrl, shift, alt } = *input;
    let crop = ctx.crop_mode;
    let nudge = |arrow| A::NudgeCrop { arrow, ctrl, shift };
    match key {
        Key::Escape => {
            if crop {
                Some(A::CancelCrop)
            } else if ctx.settings_visible {
                Some(A::CloseSettings)
            } else if ctx.full_screen {
                Some(if ctx.exit_on_esc { A::CloseWindow } else { A::ExitFullScreen })
            } else if ctx.slideshow_running {
                Some(A::StopSlideshow)
            } else {
                None
            }
        }
        Key::Enter => Some(if crop { A::ApplyCrop } else { A::ToggleFullScreen }),
        Key::F11 => Some(A::ToggleFullScreen),
        Key::Right => Some(if crop { nudge(Arrow::Right) } else { A::Next }),
        Key::Left => Some(if crop { nudge(Arrow::Left) } else { A::Previous }),
        Key::Up => crop.then(|| nudge(Arrow::Up)),
        Key::Down => crop.then(|| nudge(Arrow::Down)),
        Key::Space => (!crop).then_some(A::Next),
        Key::PageDown if !alt => (!crop).then_some(A::Next),
        Key::Backspace => (!crop).then_some(A::Previous),
        Key::PageUp if !alt => (!crop).then_some(A::Previous),
        Key::PageDown => Some(A::NextFrame),
        Key::PageUp => Some(A::PrevFrame),
        Key::Home => Some(A::First),
        Key::End => Some(A::Last),
        Key::Delete => Some(A::Delete),
        Key::F2 => Some(A::Rename),
        Key::Char(c) => match c {
            'm' if !ctrl && crop => Some(A::ToggleMcuSnap),
            'x' if !ctrl && crop => Some(A::SwapCropAspect),
            'o' => Some(A::Open),
            's' if ctrl && shift => Some(A::SaveLossless),
            's' => Some(if crop { A::SaveLossless } else { A::SaveAs }),
            'c' if ctrl => Some(A::Copy),
            'c' => Some(A::Crop),
            'l' if !ctrl => Some(A::RotateLeft),
            'r' if !ctrl => Some(if crop { A::ResetCrop } else { A::RotateRight }),
            'r' => Some(A::Resize),
            'h' if !ctrl && !shift => Some(A::FlipHorizontal),
            'v' if !ctrl => Some(A::FlipVertical),
            'z' if ctrl => Some(A::Undo),
            'y' if ctrl => Some(A::Redo),
            'g' if ctrl => Some(A::Grayscale),
            'u' if shift => Some(A::AutoAdjust),
            'f' | '0' => Some(A::Fit),
            '1' => Some(A::ActualSize),
            '+' | '=' => Some(A::ZoomIn),
            '-' | '_' => Some(A::ZoomOut),
            'i' => Some(A::ToggleInfo),
            't' => Some(A::ToggleThumbnails),
            'w' => Some(A::ToggleSlideshow),
            'b' => Some(A::Batch),
            'p' if ctrl => Some(A::Print),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(key: Key) -> KeyInput {
        KeyInput::plain(key)
    }
    fn ctrl(key: Key) -> KeyInput {
        KeyInput { ctrl: true, ..k(key) }
    }
    fn shift(key: Key) -> KeyInput {
        KeyInput { shift: true, ..k(key) }
    }
    fn alt(key: Key) -> KeyInput {
        KeyInput { alt: true, ..k(key) }
    }
    fn c(ch: char) -> Key {
        Key::char(ch)
    }
    const NONE: KeyContext = KeyContext { crop_mode: false, settings_visible: false, full_screen: false, slideshow_running: false, exit_on_esc: false };
    const CROP: KeyContext = KeyContext { crop_mode: true, ..NONE };

    #[test]
    fn escape_crop_first() {
        let ctx = KeyContext { crop_mode: true, settings_visible: true, full_screen: true, slideshow_running: true, exit_on_esc: true };
        assert_eq!(map_key(&k(Key::Escape), &ctx), Some(Action::CancelCrop));
    }

    #[test]
    fn escape_settings_second() {
        let ctx = KeyContext { settings_visible: true, full_screen: true, slideshow_running: true, ..NONE };
        assert_eq!(map_key(&k(Key::Escape), &ctx), Some(Action::CloseSettings));
    }

    #[test]
    fn escape_full_screen_third() {
        let ctx = KeyContext { full_screen: true, slideshow_running: true, ..NONE };
        assert_eq!(map_key(&k(Key::Escape), &ctx), Some(Action::ExitFullScreen));
        let ctx = KeyContext { exit_on_esc: true, ..ctx };
        assert_eq!(map_key(&k(Key::Escape), &ctx), Some(Action::CloseWindow));
    }

    #[test]
    fn escape_slideshow_last() {
        let ctx = KeyContext { slideshow_running: true, ..NONE };
        assert_eq!(map_key(&k(Key::Escape), &ctx), Some(Action::StopSlideshow));
        assert_eq!(map_key(&k(Key::Escape), &NONE), None);
    }

    #[test]
    fn enter_and_f11() {
        assert_eq!(map_key(&k(Key::Enter), &NONE), Some(Action::ToggleFullScreen));
        assert_eq!(map_key(&k(Key::Enter), &CROP), Some(Action::ApplyCrop));
        assert_eq!(map_key(&k(Key::F11), &CROP), Some(Action::ToggleFullScreen));
    }

    #[test]
    fn open_with_any_modifier() {
        for input in [k(c('o')), ctrl(c('o')), shift(c('O')), alt(c('o'))] {
            assert_eq!(map_key(&input, &NONE), Some(Action::Open));
        }
    }

    #[test]
    fn save_keys() {
        let ctrl_shift_s = KeyInput { ctrl: true, shift: true, ..k(c('S')) };
        assert_eq!(map_key(&ctrl_shift_s, &NONE), Some(Action::SaveLossless));
        assert_eq!(map_key(&k(c('s')), &NONE), Some(Action::SaveAs));
        assert_eq!(map_key(&ctrl(c('s')), &NONE), Some(Action::SaveAs));
        assert_eq!(map_key(&k(c('s')), &CROP), Some(Action::SaveLossless));
    }

    #[test]
    fn copy_and_crop() {
        assert_eq!(map_key(&ctrl(c('c')), &NONE), Some(Action::Copy));
        assert_eq!(map_key(&k(c('c')), &NONE), Some(Action::Crop));
        assert_eq!(map_key(&shift(c('C')), &NONE), Some(Action::Crop));
    }

    #[test]
    fn rotate_resize_flip() {
        assert_eq!(map_key(&k(c('l')), &NONE), Some(Action::RotateLeft));
        assert_eq!(map_key(&ctrl(c('l')), &NONE), None);
        assert_eq!(map_key(&k(c('r')), &NONE), Some(Action::RotateRight));
        assert_eq!(map_key(&k(c('r')), &CROP), Some(Action::ResetCrop));
        assert_eq!(map_key(&ctrl(c('r')), &NONE), Some(Action::Resize));
        assert_eq!(map_key(&k(c('h')), &NONE), Some(Action::FlipHorizontal));
        assert_eq!(map_key(&shift(c('H')), &NONE), None);
        assert_eq!(map_key(&ctrl(c('h')), &NONE), None);
        assert_eq!(map_key(&k(c('v')), &NONE), Some(Action::FlipVertical));
        assert_eq!(map_key(&ctrl(c('v')), &NONE), None);
    }

    #[test]
    fn edit_shortcuts() {
        assert_eq!(map_key(&ctrl(c('z')), &NONE), Some(Action::Undo));
        assert_eq!(map_key(&ctrl(c('y')), &NONE), Some(Action::Redo));
        assert_eq!(map_key(&ctrl(c('g')), &NONE), Some(Action::Grayscale));
        assert_eq!(map_key(&shift(c('U')), &NONE), Some(Action::AutoAdjust));
        assert_eq!(map_key(&k(c('z')), &NONE), None);
        assert_eq!(map_key(&k(c('u')), &NONE), None);
    }

    #[test]
    fn zoom_keys() {
        assert_eq!(map_key(&k(c('f')), &NONE), Some(Action::Fit));
        assert_eq!(map_key(&k(c('0')), &NONE), Some(Action::Fit));
        assert_eq!(map_key(&k(c('1')), &NONE), Some(Action::ActualSize));
        for ch in ['+', '='] {
            assert_eq!(map_key(&k(c(ch)), &NONE), Some(Action::ZoomIn));
        }
        for ch in ['-', '_'] {
            assert_eq!(map_key(&k(c(ch)), &NONE), Some(Action::ZoomOut));
        }
    }

    #[test]
    fn file_and_panel_keys() {
        assert_eq!(map_key(&k(Key::Delete), &NONE), Some(Action::Delete));
        assert_eq!(map_key(&k(Key::F2), &NONE), Some(Action::Rename));
        assert_eq!(map_key(&k(c('i')), &NONE), Some(Action::ToggleInfo));
        assert_eq!(map_key(&k(c('t')), &NONE), Some(Action::ToggleThumbnails));
        assert_eq!(map_key(&k(c('w')), &NONE), Some(Action::ToggleSlideshow));
        assert_eq!(map_key(&k(c('b')), &NONE), Some(Action::Batch));
        assert_eq!(map_key(&ctrl(c('p')), &NONE), Some(Action::Print));
        assert_eq!(map_key(&k(c('p')), &NONE), None);
    }

    #[test]
    fn navigation_keys() {
        assert_eq!(map_key(&k(Key::Home), &NONE), Some(Action::First));
        assert_eq!(map_key(&k(Key::End), &NONE), Some(Action::Last));
        for key in [Key::Space, Key::PageDown, Key::Right] {
            assert_eq!(map_key(&k(key), &NONE), Some(Action::Next), "{key:?}");
        }
        for key in [Key::Backspace, Key::PageUp, Key::Left] {
            assert_eq!(map_key(&k(key), &NONE), Some(Action::Previous), "{key:?}");
        }
        assert_eq!(map_key(&k(Key::Space), &CROP), None);
        assert_eq!(map_key(&k(Key::Up), &NONE), None);
        assert_eq!(map_key(&alt(Key::Space), &NONE), Some(Action::Next), "the legacy Space case had no Alt guard");
    }

    #[test]
    fn frame_keys_need_alt() {
        assert_eq!(map_key(&alt(Key::PageDown), &NONE), Some(Action::NextFrame));
        assert_eq!(map_key(&alt(Key::PageUp), &NONE), Some(Action::PrevFrame));
        assert_eq!(map_key(&alt(Key::PageDown), &CROP), Some(Action::NextFrame));
    }

    #[test]
    fn arrows_nudge_in_crop_mode() {
        let input = KeyInput { ctrl: true, shift: true, ..k(Key::Up) };
        assert_eq!(map_key(&input, &CROP), Some(Action::NudgeCrop { arrow: Arrow::Up, ctrl: true, shift: true }));
        assert_eq!(map_key(&k(Key::Left), &CROP), Some(Action::NudgeCrop { arrow: Arrow::Left, ctrl: false, shift: false }));
    }

    #[test]
    fn crop_only_letters() {
        assert_eq!(map_key(&k(c('m')), &CROP), Some(Action::ToggleMcuSnap));
        assert_eq!(map_key(&k(c('m')), &NONE), None);
        assert_eq!(map_key(&ctrl(c('m')), &CROP), None);
        assert_eq!(map_key(&k(c('x')), &CROP), Some(Action::SwapCropAspect));
        assert_eq!(map_key(&k(c('x')), &NONE), None);
    }
}
