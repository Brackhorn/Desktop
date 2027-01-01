//! Keyboard input to terminal byte sequences.

use alacritty_terminal::term::TermMode;
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};

/// xterm modifier parameter: 1 + shift + 2·alt + 4·ctrl.
fn mod_param(m: &Modifiers) -> u8 {
    1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8
}

/// What Ctrl and a letter is: for a Ctrl that was pressed on the quick keys, which the keyboard knows nothing of.
pub fn with_ctrl(text: &str) -> Option<u8> {
    let mut all = text.chars();
    let (c, None) = (all.next()?, all.next()) else { return None };
    match c.to_ascii_uppercase() { ' ' | '2' => Some(0), '?' | '8' => Some(0x7f), '/' => Some(0x1f), c @ '@'..='_' => Some(c as u8 & 0x1f), _ => None }
}

/// What a key says to the program.
pub fn bytes(key: Keysym, text: Option<&str>, mods: &Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let modp = mod_param(mods);
    let csi = |final_byte: char| -> Vec<u8> {
        if modp > 1 {
            format!("\x1b[1;{modp}{final_byte}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{final_byte}").into_bytes()
        } else {
            format!("\x1b[{final_byte}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> {
        if modp > 1 {
            format!("\x1b[{n};{modp}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };
    let ss3 = |final_byte: char| -> Vec<u8> {
        if modp > 1 {
            format!("\x1b[1;{modp}{final_byte}").into_bytes()
        } else {
            format!("\x1bO{final_byte}").into_bytes()
        }
    };
    let bytes = match key {
        Keysym::Up => csi('A'),
        Keysym::Down => csi('B'),
        Keysym::Right => csi('C'),
        Keysym::Left => csi('D'),
        Keysym::Home => csi('H'),
        Keysym::End => csi('F'),
        Keysym::Insert => tilde(2),
        Keysym::Delete => tilde(3),
        Keysym::Page_Up => tilde(5),
        Keysym::Page_Down => tilde(6),
        Keysym::F1 => ss3('P'),
        Keysym::F2 => ss3('Q'),
        Keysym::F3 => ss3('R'),
        Keysym::F4 => ss3('S'),
        Keysym::F5 => tilde(15),
        Keysym::F6 => tilde(17),
        Keysym::F7 => tilde(18),
        Keysym::F8 => tilde(19),
        Keysym::F9 => tilde(20),
        Keysym::F10 => tilde(21),
        Keysym::F11 => tilde(23),
        Keysym::F12 => tilde(24),
        Keysym::BackSpace => {
            if mods.ctrl {
                vec![0x08]
            } else if mods.alt {
                vec![0x1b, 0x7f]
            } else {
                vec![0x7f]
            }
        }
        Keysym::Return | Keysym::KP_Enter => {
            if mods.alt { vec![0x1b, b'\r'] } else { vec![b'\r'] }
        }
        Keysym::Tab => vec![b'\t'],
        Keysym::ISO_Left_Tab => b"\x1b[Z".to_vec(),
        Keysym::Escape => vec![0x1b],
        _ => {
            let text = text?;
            if text.is_empty() {
                return None;
            }
            let mut out = Vec::new();
            if mods.alt {
                out.push(0x1b);
            }
            out.extend_from_slice(text.as_bytes());
            out
        }
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ctrl_from_the_quick_keys() {
        assert_eq!([with_ctrl("c"), with_ctrl("C"), with_ctrl("["), with_ctrl(" ")], [Some(3), Some(3), Some(0x1b), Some(0)]);
        assert_eq!([with_ctrl("cc"), with_ctrl(""), with_ctrl("é")], [None; 3]);
        let ctrl = Modifiers { ctrl: true, ..Default::default() };
        assert_eq!(bytes(Keysym::Left, None, &ctrl, TermMode::empty()).unwrap(), b"\x1b[1;5D");
        assert_eq!(bytes(Keysym::Left, None, &Modifiers::default(), TermMode::APP_CURSOR).unwrap(), b"\x1bOD");
    }
}
