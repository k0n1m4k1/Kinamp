//! Campo de texto de una línea (búsqueda, etiquetas, nombres de categoría).
//! Teclas: caracteres, Retroceso, Supr, ←/→, Inicio/Fin, Ctrl+V (pegar), Ctrl+A (todo),
//! Intro (aceptar), Esc (soltar el foco).

use winit::keyboard::{Key, NamedKey};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextField {
    pub text: String,
    /// Posición del cursor en bytes (siempre en frontera de carácter).
    pub caret: usize,
    /// Todo seleccionado (Ctrl+A): lo siguiente que se escriba lo sustituye.
    pub all: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKey {
    Edited,
    Moved,
    Submit,
    Cancel,
    Ignored,
}

/// Tope de longitud (etiquetas, URLs): evita pegar un portapapeles de megas.
const MAX: usize = 4096;

impl TextField {
    pub fn new(s: &str) -> TextField {
        TextField { text: s.to_string(), caret: s.len(), all: false }
    }

    pub fn set(&mut self, s: &str) {
        self.text = s.to_string();
        self.caret = self.text.len();
        self.all = false;
    }

    fn prev(&self) -> usize {
        self.text[..self.caret].char_indices().next_back().map(|(i, _)| i).unwrap_or(0)
    }

    fn next(&self) -> usize {
        self.text[self.caret..].chars().next().map(|c| self.caret + c.len_utf8()).unwrap_or(self.caret)
    }

    pub fn insert(&mut self, s: &str) {
        if self.all {
            self.text.clear();
            self.caret = 0;
            self.all = false;
        }
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        let room = MAX.saturating_sub(self.text.len());
        let clean: String = clean.chars().scan(0, |n, c| {
            *n += c.len_utf8();
            (*n <= room).then_some(c)
        }).collect();
        self.text.insert_str(self.caret, &clean);
        self.caret += clean.len();
    }

    pub fn key(&mut self, key: &Key, text: Option<&str>, ctrl: bool, paste: impl FnOnce() -> Option<String>) -> FieldKey {
        match key {
            Key::Named(NamedKey::Enter) => FieldKey::Submit,
            Key::Named(NamedKey::Escape) => FieldKey::Cancel,
            Key::Named(NamedKey::Backspace) => {
                if self.all {
                    self.set("");
                } else if self.caret > 0 {
                    let p = self.prev();
                    self.text.replace_range(p..self.caret, "");
                    self.caret = p;
                }
                FieldKey::Edited
            }
            Key::Named(NamedKey::Delete) => {
                if self.all {
                    self.set("");
                } else if self.caret < self.text.len() {
                    let n = self.next();
                    self.text.replace_range(self.caret..n, "");
                }
                FieldKey::Edited
            }
            Key::Named(NamedKey::ArrowLeft) => {
                self.all = false;
                self.caret = self.prev();
                FieldKey::Moved
            }
            Key::Named(NamedKey::ArrowRight) => {
                self.all = false;
                self.caret = self.next();
                FieldKey::Moved
            }
            Key::Named(NamedKey::Home) => {
                self.all = false;
                self.caret = 0;
                FieldKey::Moved
            }
            Key::Named(NamedKey::End) => {
                self.all = false;
                self.caret = self.text.len();
                FieldKey::Moved
            }
            Key::Character(c) if ctrl => match c.to_lowercase().as_str() {
                "v" => {
                    if let Some(s) = paste() {
                        self.insert(s.lines().next().unwrap_or(""));
                    }
                    FieldKey::Edited
                }
                "a" => {
                    self.all = true;
                    self.caret = self.text.len();
                    FieldKey::Moved
                }
                _ => FieldKey::Ignored,
            },
            _ => match text {
                Some(t) if !t.chars().all(char::is_control) && !ctrl => {
                    self.insert(t);
                    FieldKey::Edited
                }
                _ => FieldKey::Ignored,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::SmolStr;

    fn ch(f: &mut TextField, s: &str) -> FieldKey {
        f.key(&Key::Character(SmolStr::new(s)), Some(s), false, || None)
    }

    #[test]
    fn edit_utf8_and_keys() {
        let mut f = TextField::default();
        for c in ["a", "ñ", "€", "b"] {
            ch(&mut f, c);
        }
        assert_eq!((f.text.as_str(), f.caret), ("añ€b", 7));
        f.key(&Key::Named(NamedKey::ArrowLeft), None, false, || None);
        f.key(&Key::Named(NamedKey::Backspace), None, false, || None);
        assert_eq!((f.text.as_str(), f.caret), ("añb", 3));
        f.key(&Key::Named(NamedKey::Home), None, false, || None);
        f.key(&Key::Named(NamedKey::Delete), None, false, || None);
        assert_eq!((f.text.as_str(), f.caret), ("ñb", 0));
        f.key(&Key::Character(SmolStr::new("v")), Some("v"), true, || Some("x\ny".into()));
        assert_eq!(f.text, "xñb");
        f.key(&Key::Character(SmolStr::new("a")), Some("a"), true, || None);
        ch(&mut f, "z");
        assert_eq!((f.text.as_str(), f.caret), ("z", 1));
        assert_eq!(f.key(&Key::Named(NamedKey::Enter), None, false, || None), FieldKey::Submit);
        // Los caracteres de control no se insertan.
        assert_eq!(ch(&mut f, "\u{8}"), FieldKey::Ignored);
        f.insert(&"x".repeat(10_000));
        assert_eq!(f.text.len(), MAX);
    }
}
