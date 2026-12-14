//! Esquema de skins clásicos (Winamp 2.x): hojas de sprites, sprites y posiciones.
//!
//! Fuente de las coordenadas: Webamp (MIT, © 2015 Jordan Eldredge),
//! `packages/webamp/js/skinSprites.ts`, `css/main-window.css`,
//! `css/equalizer-window.css`, `css/playlist-window.css`, `js/constants.ts`
//! (rama master, consultado 2026-12-04). Unidades: píxeles lógicos de escala 1.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sheet {
    Main,
    Cbuttons,
    Titlebar,
    Shufrep,
    Posbar,
    Volume,
    Balance,
    Numbers,
    NumsEx,
    Text,
    Monoster,
    Playpaus,
    Eqmain,
    EqEx,
    Pledit,
    /// Ventanas genéricas (Media Library de Winamp 2.9/5): marco, título y fuente.
    Gen,
    /// Botones, barras de scroll y colores de las ventanas genéricas.
    GenEx,
}

impl Sheet {
    pub const ALL: [Sheet; 17] = [
        Sheet::Main,
        Sheet::Cbuttons,
        Sheet::Titlebar,
        Sheet::Shufrep,
        Sheet::Posbar,
        Sheet::Volume,
        Sheet::Balance,
        Sheet::Numbers,
        Sheet::NumsEx,
        Sheet::Text,
        Sheet::Monoster,
        Sheet::Playpaus,
        Sheet::Eqmain,
        Sheet::EqEx,
        Sheet::Pledit,
        Sheet::Gen,
        Sheet::GenEx,
    ];
    /// Nombre de fichero sin extensión (minúsculas).
    pub fn file(self) -> &'static str {
        match self {
            Sheet::Main => "main",
            Sheet::Cbuttons => "cbuttons",
            Sheet::Titlebar => "titlebar",
            Sheet::Shufrep => "shufrep",
            Sheet::Posbar => "posbar",
            Sheet::Volume => "volume",
            Sheet::Balance => "balance",
            Sheet::Numbers => "numbers",
            Sheet::NumsEx => "nums_ex",
            Sheet::Text => "text",
            Sheet::Monoster => "monoster",
            Sheet::Playpaus => "playpaus",
            Sheet::Eqmain => "eqmain",
            Sheet::EqEx => "eq_ex",
            Sheet::Pledit => "pledit",
            Sheet::Gen => "gen",
            Sheet::GenEx => "genex",
        }
    }
    /// Tamaño mínimo de la hoja a escala 1 (max x+w, max y+h de sus sprites).
    pub fn min_size(self) -> (u32, u32) {
        let mut w = 0;
        let mut h = 0;
        for s in SPRITES.iter().filter(|s| s.0 == self) {
            w = w.max(s.2 + s.4);
            h = h.max(s.3 + s.5);
        }
        (w, h)
    }
}

/// (hoja, nombre, x, y, w, h)
pub type SpriteDef = (Sheet, &'static str, u32, u32, u32, u32);

use Sheet::*;

pub const SPRITES: &[SpriteDef] = &[
    (Balance, "MAIN_BALANCE_BACKGROUND", 9, 0, 38, 420),
    (Balance, "MAIN_BALANCE_THUMB", 15, 422, 14, 11),
    (Balance, "MAIN_BALANCE_THUMB_ACTIVE", 0, 422, 14, 11),
    (Cbuttons, "MAIN_PREVIOUS_BUTTON", 0, 0, 23, 18),
    (Cbuttons, "MAIN_PREVIOUS_BUTTON_ACTIVE", 0, 18, 23, 18),
    (Cbuttons, "MAIN_PLAY_BUTTON", 23, 0, 23, 18),
    (Cbuttons, "MAIN_PLAY_BUTTON_ACTIVE", 23, 18, 23, 18),
    (Cbuttons, "MAIN_PAUSE_BUTTON", 46, 0, 23, 18),
    (Cbuttons, "MAIN_PAUSE_BUTTON_ACTIVE", 46, 18, 23, 18),
    (Cbuttons, "MAIN_STOP_BUTTON", 69, 0, 23, 18),
    (Cbuttons, "MAIN_STOP_BUTTON_ACTIVE", 69, 18, 23, 18),
    (Cbuttons, "MAIN_NEXT_BUTTON", 92, 0, 23, 18),
    (Cbuttons, "MAIN_NEXT_BUTTON_ACTIVE", 92, 18, 22, 18),
    (Cbuttons, "MAIN_EJECT_BUTTON", 114, 0, 22, 16),
    (Cbuttons, "MAIN_EJECT_BUTTON_ACTIVE", 114, 16, 22, 16),
    (Main, "MAIN_WINDOW_BACKGROUND", 0, 0, 275, 116),
    (Monoster, "MAIN_STEREO", 0, 12, 29, 12),
    (Monoster, "MAIN_STEREO_SELECTED", 0, 0, 29, 12),
    (Monoster, "MAIN_MONO", 29, 12, 27, 12),
    (Monoster, "MAIN_MONO_SELECTED", 29, 0, 27, 12),
    (Numbers, "NO_MINUS_SIGN", 9, 6, 5, 1),
    (Numbers, "MINUS_SIGN", 20, 6, 5, 1),
    (Numbers, "DIGIT_0", 0, 0, 9, 13),
    (Numbers, "DIGIT_1", 9, 0, 9, 13),
    (Numbers, "DIGIT_2", 18, 0, 9, 13),
    (Numbers, "DIGIT_3", 27, 0, 9, 13),
    (Numbers, "DIGIT_4", 36, 0, 9, 13),
    (Numbers, "DIGIT_5", 45, 0, 9, 13),
    (Numbers, "DIGIT_6", 54, 0, 9, 13),
    (Numbers, "DIGIT_7", 63, 0, 9, 13),
    (Numbers, "DIGIT_8", 72, 0, 9, 13),
    (Numbers, "DIGIT_9", 81, 0, 9, 13),
    (NumsEx, "NO_MINUS_SIGN_EX", 90, 0, 9, 13),
    (NumsEx, "MINUS_SIGN_EX", 99, 0, 9, 13),
    (NumsEx, "DIGIT_0_EX", 0, 0, 9, 13),
    (NumsEx, "DIGIT_1_EX", 9, 0, 9, 13),
    (NumsEx, "DIGIT_2_EX", 18, 0, 9, 13),
    (NumsEx, "DIGIT_3_EX", 27, 0, 9, 13),
    (NumsEx, "DIGIT_4_EX", 36, 0, 9, 13),
    (NumsEx, "DIGIT_5_EX", 45, 0, 9, 13),
    (NumsEx, "DIGIT_6_EX", 54, 0, 9, 13),
    (NumsEx, "DIGIT_7_EX", 63, 0, 9, 13),
    (NumsEx, "DIGIT_8_EX", 72, 0, 9, 13),
    (NumsEx, "DIGIT_9_EX", 81, 0, 9, 13),
    (Playpaus, "MAIN_PLAYING_INDICATOR", 0, 0, 9, 9),
    (Playpaus, "MAIN_PAUSED_INDICATOR", 9, 0, 9, 9),
    (Playpaus, "MAIN_STOPPED_INDICATOR", 18, 0, 9, 9),
    (Playpaus, "MAIN_NOT_WORKING_INDICATOR", 36, 0, 3, 9),
    (Playpaus, "MAIN_WORKING_INDICATOR", 39, 0, 3, 9),
    (Pledit, "PLAYLIST_TOP_TILE", 127, 21, 25, 20),
    (Pledit, "PLAYLIST_TOP_LEFT_CORNER", 0, 21, 25, 20),
    (Pledit, "PLAYLIST_TITLE_BAR", 26, 21, 100, 20),
    (Pledit, "PLAYLIST_TOP_RIGHT_CORNER", 153, 21, 25, 20),
    (Pledit, "PLAYLIST_TOP_TILE_SELECTED", 127, 0, 25, 20),
    (Pledit, "PLAYLIST_TOP_LEFT_SELECTED", 0, 0, 25, 20),
    (Pledit, "PLAYLIST_TITLE_BAR_SELECTED", 26, 0, 100, 20),
    (Pledit, "PLAYLIST_TOP_RIGHT_CORNER_SELECTED", 153, 0, 25, 20),
    (Pledit, "PLAYLIST_LEFT_TILE", 0, 42, 12, 29),
    (Pledit, "PLAYLIST_RIGHT_TILE", 31, 42, 20, 29),
    (Pledit, "PLAYLIST_BOTTOM_TILE", 179, 0, 25, 38),
    (Pledit, "PLAYLIST_BOTTOM_LEFT_CORNER", 0, 72, 125, 38),
    (Pledit, "PLAYLIST_BOTTOM_RIGHT_CORNER", 126, 72, 150, 38),
    (Pledit, "PLAYLIST_VISUALIZER_BACKGROUND", 205, 0, 75, 38),
    (Pledit, "PLAYLIST_SCROLL_HANDLE_SELECTED", 61, 53, 8, 18),
    (Pledit, "PLAYLIST_SCROLL_HANDLE", 52, 53, 8, 18),
    (Pledit, "PLAYLIST_ADD_URL", 0, 111, 22, 18),
    (Pledit, "PLAYLIST_ADD_URL_SELECTED", 23, 111, 22, 18),
    (Pledit, "PLAYLIST_ADD_DIR", 0, 130, 22, 18),
    (Pledit, "PLAYLIST_ADD_DIR_SELECTED", 23, 130, 22, 18),
    (Pledit, "PLAYLIST_ADD_FILE", 0, 149, 22, 18),
    (Pledit, "PLAYLIST_ADD_FILE_SELECTED", 23, 149, 22, 18),
    (Pledit, "PLAYLIST_REMOVE_ALL", 54, 111, 22, 18),
    (Pledit, "PLAYLIST_REMOVE_ALL_SELECTED", 77, 111, 22, 18),
    (Pledit, "PLAYLIST_CROP", 54, 130, 22, 18),
    (Pledit, "PLAYLIST_CROP_SELECTED", 77, 130, 22, 18),
    (Pledit, "PLAYLIST_REMOVE_SELECTED", 54, 149, 22, 18),
    (Pledit, "PLAYLIST_REMOVE_SELECTED_SELECTED", 77, 149, 22, 18),
    (Pledit, "PLAYLIST_REMOVE_MISC", 54, 168, 22, 18),
    (Pledit, "PLAYLIST_REMOVE_MISC_SELECTED", 77, 168, 22, 18),
    (Pledit, "PLAYLIST_INVERT_SELECTION", 104, 111, 22, 18),
    (Pledit, "PLAYLIST_INVERT_SELECTION_SELECTED", 127, 111, 22, 18),
    (Pledit, "PLAYLIST_SELECT_ZERO", 104, 130, 22, 18),
    (Pledit, "PLAYLIST_SELECT_ZERO_SELECTED", 127, 130, 22, 18),
    (Pledit, "PLAYLIST_SELECT_ALL", 104, 149, 22, 18),
    (Pledit, "PLAYLIST_SELECT_ALL_SELECTED", 127, 149, 22, 18),
    (Pledit, "PLAYLIST_SORT_LIST", 154, 111, 22, 18),
    (Pledit, "PLAYLIST_SORT_LIST_SELECTED", 177, 111, 22, 18),
    (Pledit, "PLAYLIST_FILE_INFO", 154, 130, 22, 18),
    (Pledit, "PLAYLIST_FILE_INFO_SELECTED", 177, 130, 22, 18),
    (Pledit, "PLAYLIST_MISC_OPTIONS", 154, 149, 22, 18),
    (Pledit, "PLAYLIST_MISC_OPTIONS_SELECTED", 177, 149, 22, 18),
    (Pledit, "PLAYLIST_NEW_LIST", 204, 111, 22, 18),
    (Pledit, "PLAYLIST_NEW_LIST_SELECTED", 227, 111, 22, 18),
    (Pledit, "PLAYLIST_SAVE_LIST", 204, 130, 22, 18),
    (Pledit, "PLAYLIST_SAVE_LIST_SELECTED", 227, 130, 22, 18),
    (Pledit, "PLAYLIST_LOAD_LIST", 204, 149, 22, 18),
    (Pledit, "PLAYLIST_LOAD_LIST_SELECTED", 227, 149, 22, 18),
    (Pledit, "PLAYLIST_ADD_MENU_BAR", 48, 111, 3, 54),
    (Pledit, "PLAYLIST_REMOVE_MENU_BAR", 100, 111, 3, 72),
    (Pledit, "PLAYLIST_SELECT_MENU_BAR", 150, 111, 3, 54),
    (Pledit, "PLAYLIST_MISC_MENU_BAR", 200, 111, 3, 54),
    (Pledit, "PLAYLIST_LIST_BAR", 250, 111, 3, 54),
    (Pledit, "PLAYLIST_CLOSE_SELECTED", 52, 42, 9, 9),
    (Pledit, "PLAYLIST_COLLAPSE_SELECTED", 62, 42, 9, 9),
    // Modo compacto (Webamp skinSprites.ts).
    (Pledit, "PLAYLIST_EXPAND_SELECTED", 150, 42, 9, 9),
    (Pledit, "PLAYLIST_SHADE_BACKGROUND", 72, 57, 25, 14),
    (Pledit, "PLAYLIST_SHADE_BACKGROUND_LEFT", 72, 42, 25, 14),
    (Pledit, "PLAYLIST_SHADE_BACKGROUND_RIGHT", 99, 57, 50, 14),
    (Pledit, "PLAYLIST_SHADE_BACKGROUND_RIGHT_SELECTED", 99, 42, 50, 14),
    (EqEx, "EQ_SHADE_BACKGROUND_SELECTED", 0, 0, 275, 14),
    (EqEx, "EQ_SHADE_BACKGROUND", 0, 15, 275, 14),
    (EqEx, "EQ_SHADE_VOLUME_SLIDER_LEFT", 1, 30, 3, 7),
    (EqEx, "EQ_SHADE_VOLUME_SLIDER_CENTER", 4, 30, 3, 7),
    (EqEx, "EQ_SHADE_VOLUME_SLIDER_RIGHT", 7, 30, 3, 7),
    (EqEx, "EQ_SHADE_BALANCE_SLIDER_LEFT", 11, 30, 3, 7),
    (EqEx, "EQ_SHADE_BALANCE_SLIDER_CENTER", 14, 30, 3, 7),
    (EqEx, "EQ_SHADE_BALANCE_SLIDER_RIGHT", 17, 30, 3, 7),
    (EqEx, "EQ_MAXIMIZE_BUTTON_ACTIVE", 1, 38, 9, 9),
    (EqEx, "EQ_MINIMIZE_BUTTON_ACTIVE", 1, 47, 9, 9),
    (EqEx, "EQ_SHADE_CLOSE_BUTTON", 11, 38, 9, 9),
    (EqEx, "EQ_SHADE_CLOSE_BUTTON_ACTIVE", 11, 47, 9, 9),
    (Eqmain, "EQ_WINDOW_BACKGROUND", 0, 0, 275, 116),
    (Eqmain, "EQ_TITLE_BAR", 0, 149, 275, 14),
    (Eqmain, "EQ_TITLE_BAR_SELECTED", 0, 134, 275, 14),
    (Eqmain, "EQ_SLIDER_BACKGROUND", 13, 164, 209, 129),
    (Eqmain, "EQ_SLIDER_THUMB", 0, 164, 11, 11),
    (Eqmain, "EQ_SLIDER_THUMB_SELECTED", 0, 176, 11, 11),
    (Eqmain, "EQ_CLOSE_BUTTON", 0, 116, 9, 9),
    (Eqmain, "EQ_CLOSE_BUTTON_ACTIVE", 0, 125, 9, 9),
    (Eqmain, "EQ_ON_BUTTON", 10, 119, 26, 12),
    (Eqmain, "EQ_ON_BUTTON_DEPRESSED", 128, 119, 26, 12),
    (Eqmain, "EQ_ON_BUTTON_SELECTED", 69, 119, 26, 12),
    (Eqmain, "EQ_ON_BUTTON_SELECTED_DEPRESSED", 187, 119, 26, 12),
    (Eqmain, "EQ_AUTO_BUTTON", 36, 119, 32, 12),
    (Eqmain, "EQ_AUTO_BUTTON_DEPRESSED", 154, 119, 32, 12),
    (Eqmain, "EQ_AUTO_BUTTON_SELECTED", 95, 119, 32, 12),
    (Eqmain, "EQ_AUTO_BUTTON_SELECTED_DEPRESSED", 213, 119, 32, 12),
    (Eqmain, "EQ_GRAPH_BACKGROUND", 0, 294, 113, 19),
    (Eqmain, "EQ_GRAPH_LINE_COLORS", 115, 294, 1, 19),
    (Eqmain, "EQ_PRESETS_BUTTON", 224, 164, 44, 12),
    (Eqmain, "EQ_PRESETS_BUTTON_SELECTED", 224, 176, 44, 12),
    (Eqmain, "EQ_PREAMP_LINE", 0, 314, 113, 1),
    (Posbar, "MAIN_POSITION_SLIDER_BACKGROUND", 0, 0, 248, 10),
    (Posbar, "MAIN_POSITION_SLIDER_THUMB", 248, 0, 29, 10),
    (Posbar, "MAIN_POSITION_SLIDER_THUMB_SELECTED", 278, 0, 29, 10),
    (Shufrep, "MAIN_SHUFFLE_BUTTON", 28, 0, 47, 15),
    (Shufrep, "MAIN_SHUFFLE_BUTTON_DEPRESSED", 28, 15, 47, 15),
    (Shufrep, "MAIN_SHUFFLE_BUTTON_SELECTED", 28, 30, 47, 15),
    (Shufrep, "MAIN_SHUFFLE_BUTTON_SELECTED_DEPRESSED", 28, 45, 47, 15),
    (Shufrep, "MAIN_REPEAT_BUTTON", 0, 0, 28, 15),
    (Shufrep, "MAIN_REPEAT_BUTTON_DEPRESSED", 0, 15, 28, 15),
    (Shufrep, "MAIN_REPEAT_BUTTON_SELECTED", 0, 30, 28, 15),
    (Shufrep, "MAIN_REPEAT_BUTTON_SELECTED_DEPRESSED", 0, 45, 28, 15),
    (Shufrep, "MAIN_EQ_BUTTON", 0, 61, 23, 12),
    (Shufrep, "MAIN_EQ_BUTTON_SELECTED", 0, 73, 23, 12),
    (Shufrep, "MAIN_EQ_BUTTON_DEPRESSED", 46, 61, 23, 12),
    (Shufrep, "MAIN_EQ_BUTTON_DEPRESSED_SELECTED", 46, 73, 23, 12),
    (Shufrep, "MAIN_PLAYLIST_BUTTON", 23, 61, 23, 12),
    (Shufrep, "MAIN_PLAYLIST_BUTTON_SELECTED", 23, 73, 23, 12),
    (Shufrep, "MAIN_PLAYLIST_BUTTON_DEPRESSED", 69, 61, 23, 12),
    (Shufrep, "MAIN_PLAYLIST_BUTTON_DEPRESSED_SELECTED", 69, 73, 23, 12),
    (Titlebar, "MAIN_TITLE_BAR", 27, 15, 275, 14),
    (Titlebar, "MAIN_TITLE_BAR_SELECTED", 27, 0, 275, 14),
    (Titlebar, "MAIN_OPTIONS_BUTTON", 0, 0, 9, 9),
    (Titlebar, "MAIN_OPTIONS_BUTTON_DEPRESSED", 0, 9, 9, 9),
    (Titlebar, "MAIN_MINIMIZE_BUTTON", 9, 0, 9, 9),
    (Titlebar, "MAIN_MINIMIZE_BUTTON_DEPRESSED", 9, 9, 9, 9),
    (Titlebar, "MAIN_SHADE_BUTTON", 0, 18, 9, 9),
    (Titlebar, "MAIN_SHADE_BUTTON_DEPRESSED", 9, 18, 9, 9),
    (Titlebar, "MAIN_SHADE_BUTTON_SELECTED", 0, 27, 9, 9),
    (Titlebar, "MAIN_SHADE_BUTTON_SELECTED_DEPRESSED", 9, 27, 9, 9),
    (Titlebar, "MAIN_SHADE_BACKGROUND", 27, 42, 275, 14),
    (Titlebar, "MAIN_SHADE_BACKGROUND_SELECTED", 27, 29, 275, 14),
    (Titlebar, "MAIN_SHADE_POSITION_BACKGROUND", 0, 36, 17, 7),
    (Titlebar, "MAIN_SHADE_POSITION_THUMB", 20, 36, 3, 7),
    (Titlebar, "MAIN_SHADE_POSITION_THUMB_LEFT", 17, 36, 3, 7),
    (Titlebar, "MAIN_SHADE_POSITION_THUMB_RIGHT", 23, 36, 3, 7),
    (Titlebar, "MAIN_CLOSE_BUTTON", 18, 0, 9, 9),
    (Titlebar, "MAIN_CLOSE_BUTTON_DEPRESSED", 18, 9, 9, 9),
    (Titlebar, "MAIN_CLUTTER_BAR_BACKGROUND", 304, 0, 8, 43),
    (Titlebar, "MAIN_CLUTTER_BAR_BACKGROUND_DISABLED", 312, 0, 8, 43),
    (Titlebar, "MAIN_CLUTTER_BAR_BUTTON_O_SELECTED", 304, 47, 8, 8),
    (Titlebar, "MAIN_CLUTTER_BAR_BUTTON_A_SELECTED", 312, 55, 8, 7),
    (Titlebar, "MAIN_CLUTTER_BAR_BUTTON_I_SELECTED", 320, 62, 8, 7),
    (Titlebar, "MAIN_CLUTTER_BAR_BUTTON_D_SELECTED", 328, 69, 8, 8),
    (Titlebar, "MAIN_CLUTTER_BAR_BUTTON_V_SELECTED", 336, 77, 8, 7),
    (Volume, "MAIN_VOLUME_BACKGROUND", 0, 0, 68, 420),
    (Volume, "MAIN_VOLUME_THUMB", 15, 422, 14, 11),
    (Volume, "MAIN_VOLUME_THUMB_SELECTED", 0, 422, 14, 11),
    // Ventanas genéricas (gen.bmp 194×109). Título en 6 piezas de 25×20: activa y=0,
    // inactiva y=21. Comprobado sobre base-2.91 y Winamp5 Classified.
    (Gen, "GEN_TOP_LEFT_SELECTED", 0, 0, 25, 20),
    (Gen, "GEN_TOP_LEFT_END_SELECTED", 26, 0, 25, 20),
    (Gen, "GEN_TOP_CENTER_FILL_SELECTED", 52, 0, 25, 20),
    (Gen, "GEN_TOP_RIGHT_END_SELECTED", 78, 0, 25, 20),
    (Gen, "GEN_TOP_LEFT_RIGHT_FILL_SELECTED", 104, 0, 25, 20),
    (Gen, "GEN_TOP_RIGHT_SELECTED", 130, 0, 25, 20),
    (Gen, "GEN_TOP_LEFT", 0, 21, 25, 20),
    (Gen, "GEN_TOP_LEFT_END", 26, 21, 25, 20),
    (Gen, "GEN_TOP_CENTER_FILL", 52, 21, 25, 20),
    (Gen, "GEN_TOP_RIGHT_END", 78, 21, 25, 20),
    (Gen, "GEN_TOP_LEFT_RIGHT_FILL", 104, 21, 25, 20),
    (Gen, "GEN_TOP_RIGHT", 130, 21, 25, 20),
    (Gen, "GEN_BOTTOM_LEFT", 0, 42, 125, 14),
    (Gen, "GEN_BOTTOM_RIGHT", 0, 57, 125, 14),
    (Gen, "GEN_BOTTOM_FILL", 127, 72, 25, 14),
    (Gen, "GEN_MIDDLE_LEFT", 127, 42, 11, 29),
    (Gen, "GEN_MIDDLE_LEFT_BOTTOM", 158, 42, 11, 24),
    (Gen, "GEN_MIDDLE_RIGHT", 139, 42, 8, 29),
    (Gen, "GEN_MIDDLE_RIGHT_BOTTOM", 170, 42, 8, 24),
    (Gen, "GEN_CLOSE_SELECTED", 148, 42, 9, 9),
    // Fuente del título: letras A–Z separadas por columnas del color de fondo, 7 de alto.
    (Gen, "GEN_TEXT_SELECTED", 0, 88, 194, 7),
    (Gen, "GEN_TEXT", 0, 96, 194, 7),
    // genex.bmp 130×75: botón (normal/pulsado), flechas y thumbs de scroll; colores en y=0.
    (GenEx, "GENEX_BUTTON", 0, 0, 47, 15),
    (GenEx, "GENEX_BUTTON_PRESSED", 0, 16, 47, 15),
    (GenEx, "GENEX_SCROLL_UP", 0, 31, 14, 14),
    (GenEx, "GENEX_SCROLL_DOWN", 14, 31, 14, 14),
    (GenEx, "GENEX_SCROLL_UP_PRESSED", 28, 31, 14, 14),
    (GenEx, "GENEX_SCROLL_DOWN_PRESSED", 42, 31, 14, 14),
    (GenEx, "GENEX_VSCROLL_THUMB", 56, 31, 14, 28),
    (GenEx, "GENEX_VSCROLL_THUMB_PRESSED", 70, 31, 14, 28),
    // Fila de colores: x = 48 + 2·i (fondo de lista, texto de lista, fondo de ventana,
    // texto de botón, texto de ventana, divisor, selección, cabecera fondo/texto, …).
    (GenEx, "GENEX_COLORS", 48, 0, 52, 1),
];


/// Caracteres de TEXT.bmp: (carácter, columna, fila); celdas de 5×6.
pub fn text_cell(ch: char) -> Option<(u32, u32)> {
    let c = ch.to_ascii_lowercase();
    if c.is_ascii_lowercase() {
        return Some((c as u32 - 'a' as u32, 0));
    }
    if c.is_ascii_digit() {
        return Some((c as u32 - '0' as u32, 1));
    }
    let (col, row) = match c {
        '"' => (26, 0),
        '@' => (27, 0),
        ' ' => (30, 0),
        '…' => (10, 1),
        '.' => (11, 1),
        ':' => (12, 1),
        '(' => (13, 1),
        ')' => (14, 1),
        '-' => (15, 1),
        '\'' => (16, 1),
        '!' => (17, 1),
        '_' => (18, 1),
        '+' => (19, 1),
        '\\' => (20, 1),
        '/' => (21, 1),
        '[' | '<' | '{' => (22, 1),
        ']' | '>' | '}' => (23, 1),
        '^' => (24, 1),
        '&' => (25, 1),
        '%' => (26, 1),
        ',' => (27, 1),
        '=' => (28, 1),
        '$' => (29, 1),
        '#' => (30, 1),
        'å' => (0, 2),
        'ö' => (1, 2),
        'ä' => (2, 2),
        '?' => (3, 2),
        '*' => (4, 2),
        _ => return None,
    };
    Some((col, row))
}

pub fn sprite(name: &str) -> Option<&'static SpriteDef> {
    SPRITES.iter().find(|s| s.1 == name)
}

/// Rectángulo (x, y, w, h) de un elemento en su ventana, escala 1.
pub type R = (i32, i32, i32, i32);

pub const MAIN_W: i32 = 275;
pub const MAIN_H: i32 = 116;

pub mod main_layout {
    use super::R;
    pub const TITLE: R = (0, 0, 275, 14);
    pub const OPTIONS: R = (6, 3, 9, 9);
    pub const MINIMIZE: R = (244, 3, 9, 9);
    pub const SHADE: R = (254, 3, 9, 9);
    pub const CLOSE: R = (264, 3, 9, 9);
    pub const CLUTTER: R = (10, 22, 8, 43);
    pub const PLAYPAUSE: R = (26, 28, 9, 9);
    /// x de los 4 dígitos (minutos ×2, segundos ×2) y del signo; y = 26.
    pub const TIME_Y: i32 = 26;
    pub const TIME_MINUS_X: i32 = 36;
    pub const TIME_DIGITS_X: [i32; 4] = [48, 60, 78, 90];
    pub const VISUALIZER: R = (24, 43, 76, 16);
    pub const MARQUEE: R = (111, 27, 154, 6);
    pub const KBPS: R = (111, 43, 15, 6);
    pub const KHZ: R = (156, 43, 10, 6);
    pub const MONO: R = (212, 41, 27, 12);
    pub const STEREO: R = (239, 41, 29, 12);
    pub const VOLUME: R = (107, 57, 68, 13);
    pub const BALANCE: R = (177, 57, 38, 13);
    pub const EQ_BUTTON: R = (219, 58, 23, 12);
    pub const PL_BUTTON: R = (242, 58, 23, 12);
    pub const POSITION: R = (16, 72, 248, 10);
    pub const PREV: R = (16, 88, 23, 18);
    pub const PLAY: R = (39, 88, 23, 18);
    pub const PAUSE: R = (62, 88, 23, 18);
    pub const STOP: R = (85, 88, 23, 18);
    pub const NEXT: R = (108, 88, 22, 18);
    pub const EJECT: R = (136, 89, 22, 16);
    pub const SHUFFLE: R = (164, 89, 47, 15);
    pub const REPEAT: R = (210, 89, 28, 15);
    pub const ABOUT: R = (253, 91, 13, 15);
}

pub mod eq_layout {
    use super::R;
    pub const TITLE: R = (0, 0, 275, 14);
    pub const CLOSE: R = (264, 3, 9, 9);
    pub const ON: R = (14, 18, 26, 12);
    pub const AUTO: R = (40, 18, 32, 12);
    pub const PRESETS: R = (217, 18, 44, 12);
    pub const GRAPH: R = (86, 17, 113, 19);
    /// Sliders verticales de 14×63; preamp en x=21; bandas en 78 + 18·i.
    pub const PREAMP_X: i32 = 21;
    pub const BAND_X0: i32 = 78;
    pub const BAND_DX: i32 = 18;
    pub const SLIDER_Y: i32 = 38;
    pub const SLIDER_W: i32 = 14;
    pub const SLIDER_H: i32 = 63;
}

pub mod pl_layout {
    /// Paso de redimensionado (constants.ts) y tamaño base.
    pub const SEG_W: i32 = 25;
    pub const SEG_H: i32 = 29;
    pub const TOP_H: i32 = 20;
    pub const BOTTOM_H: i32 = 38;
    pub const LEFT_W: i32 = 12;
    pub const RIGHT_W: i32 = 20;
    pub const TRACK_H: i32 = 13;
    pub const MIN_W: i32 = 275;
    pub const MIN_H: i32 = 116;
}

/// Fotograma del slider de volumen/balance (28 fotogramas cada 15 px).
/// NO VERIFICADO contra Webamp (su generador de CSS no se leyó): convención de los
/// skins clásicos, `round(f·27)`, f ∈ [0, 1] (balance: |b|).
pub fn vol_frame(f: f64) -> u32 {
    (f.clamp(0.0, 1.0) * 27.0).round() as u32
}

/// Fotograma del fondo de slider del EQ (Band.tsx): n = round(v/100·27), v ∈ [0, 100]
/// (0 = −12 dB abajo, 100 = +12 dB arriba); x = (n mod 14)·15, y = ⌊n/14⌋·65.
pub fn eq_frame(v: f64) -> (u32, u32) {
    let n = ((v.clamp(0.0, 100.0) / 100.0) * 27.0).round() as u32;
    ((n % 14) * 15, (n / 14) * 65)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_sizes() {
        assert_eq!(Sheet::Main.min_size(), (275, 116));
        assert_eq!(Sheet::Text.min_size(), (0, 0)); // TEXT se resuelve con text_cell
        assert_eq!(Sheet::Volume.min_size(), (68, 433));
        assert!(sprite("MAIN_PLAY_BUTTON").is_some());
        assert_eq!(text_cell('A'), Some((0, 0)));
        assert_eq!(text_cell('9'), Some((9, 1)));
        assert_eq!(eq_frame(0.0), (0, 0));
        assert_eq!(eq_frame(100.0), (13 * 15, 65));
    }
}
