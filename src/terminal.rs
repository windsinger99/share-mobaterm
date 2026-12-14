use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor};
use egui::{Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::sync::mpsc::Sender;

#[derive(Clone)]
pub struct EventProxy {
    pub tx: Sender<Event>,
}

impl EventListener for EventProxy {
    fn send_event(&self, event: Event) {
        let _ = self.tx.send(event);
    }
}

#[derive(Clone, Copy)]
pub struct TermSize {
    pub columns: usize,
    pub screen_lines: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }
    fn screen_lines(&self) -> usize {
        self.screen_lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

pub struct Terminal {
    pub term: Term<EventProxy>,
    processor: Processor,
    pub cols: usize,
    pub rows: usize,
    selection: Option<(Point, Point)>,
    selecting: bool,
    context_point: Option<Point>,
}

impl Terminal {
    pub fn new(cols: usize, rows: usize, scrollback: usize, proxy: EventProxy) -> Self {
        let config = Config {
            scrolling_history: scrollback,
            ..Default::default()
        };
        let size = TermSize {
            columns: cols.max(2),
            screen_lines: rows.max(1),
        };
        Self {
            term: Term::new(config, &size, proxy),
            processor: Processor::new(),
            cols: size.columns,
            rows: size.screen_lines,
            selection: None,
            selecting: false,
            context_point: None,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.processor.advance(&mut self.term, byte);
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) -> bool {
        let cols = cols.max(2);
        let rows = rows.max(1);
        if cols == self.cols && rows == self.rows {
            return false;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.resize(TermSize {
            columns: cols,
            screen_lines: rows,
        });
        true
    }

    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn clear(&mut self) {
        self.feed(b"\x1b[2J\x1b[H");
    }

    pub fn select_line(&mut self, point: Point) {
        self.selection = Some((
            Point::new(point.line, Column(0)),
            Point::new(point.line, Column(self.cols.saturating_sub(1))),
        ));
    }

    pub fn select_word(&mut self, point: Point) {
        let grid = self.term.grid();
        let row = &grid[point.line];
        let is_word = |c: char| c.is_alphanumeric() || "_-./~:@".contains(c);
        if !is_word(row[point.column].c) {
            self.selection = Some((point, point));
            return;
        }
        let mut start = point.column.0;
        while start > 0 && is_word(row[Column(start - 1)].c) {
            start -= 1;
        }
        let mut end = point.column.0;
        while end + 1 < self.cols && is_word(row[Column(end + 1)].c) {
            end += 1;
        }
        self.selection = Some((
            Point::new(point.line, Column(start)),
            Point::new(point.line, Column(end)),
        ));
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection?;
        let (start, end) = order_points(start, end);
        let grid = self.term.grid();
        let mut out = String::new();
        for line in start.line.0..=end.line.0 {
            let row = &grid[Line(line)];
            let from = if line == start.line.0 { start.column.0 } else { 0 };
            let to = if line == end.line.0 {
                end.column.0
            } else {
                self.cols.saturating_sub(1)
            };
            let mut text = String::new();
            for col in from..=to.min(self.cols.saturating_sub(1)) {
                let cell = &row[Column(col)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                text.push(cell.c);
            }
            out.push_str(text.trim_end());
            if line != end.line.0 {
                out.push('\n');
            }
        }
        let trimmed = out.trim_end().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }
}

fn order_points(a: Point, b: Point) -> (Point, Point) {
    if (a.line.0, a.column.0) <= (b.line.0, b.column.0) {
        (a, b)
    } else {
        (b, a)
    }
}

pub struct Palette {
    pub fg: Color32,
    pub bg: Color32,
    pub cursor: Color32,
    pub ansi: [Color32; 16],
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            fg: Color32::from_rgb(0xd6, 0xde, 0xeb),
            bg: Color32::from_rgb(0x0b, 0x10, 0x1a),
            cursor: Color32::from_rgb(0x7f, 0xdb, 0xca),
            ansi: [
                Color32::from_rgb(0x01, 0x11, 0x1d),
                Color32::from_rgb(0xff, 0x53, 0x70),
                Color32::from_rgb(0x7f, 0xdb, 0xca),
                Color32::from_rgb(0xff, 0xcb, 0x8b),
                Color32::from_rgb(0x82, 0xaa, 0xff),
                Color32::from_rgb(0xc7, 0x92, 0xea),
                Color32::from_rgb(0x7f, 0xdb, 0xca),
                Color32::from_rgb(0xd6, 0xde, 0xeb),
                Color32::from_rgb(0x5f, 0x7e, 0x97),
                Color32::from_rgb(0xff, 0x53, 0x70),
                Color32::from_rgb(0x7f, 0xdb, 0xca),
                Color32::from_rgb(0xff, 0xcb, 0x8b),
                Color32::from_rgb(0x82, 0xaa, 0xff),
                Color32::from_rgb(0xc7, 0x92, 0xea),
                Color32::from_rgb(0x7f, 0xdb, 0xca),
                Color32::from_rgb(0xff, 0xff, 0xff),
            ],
        }
    }
    pub fn light() -> Self {
        Self {
            fg: Color32::from_rgb(0x1f, 0x23, 0x28),
            bg: Color32::from_rgb(0xff, 0xff, 0xff),
            cursor: Color32::from_rgb(0x09, 0x69, 0xda),
            ansi: [
                Color32::from_rgb(0x24, 0x29, 0x2e),
                Color32::from_rgb(0xd7, 0x3a, 0x49),
                Color32::from_rgb(0x22, 0x8a, 0x3d),
                Color32::from_rgb(0xb0, 0x88, 0x00),
                Color32::from_rgb(0x03, 0x66, 0xd6),
                Color32::from_rgb(0x6f, 0x42, 0xc1),
                Color32::from_rgb(0x05, 0x96, 0xa5),
                Color32::from_rgb(0x6a, 0x73, 0x7d),
                Color32::from_rgb(0x95, 0x9d, 0xa5),
                Color32::from_rgb(0xcb, 0x24, 0x31),
                Color32::from_rgb(0x28, 0xa7, 0x45),
                Color32::from_rgb(0xdb, 0xa3, 0x17),
                Color32::from_rgb(0x21, 0x8b, 0xff),
                Color32::from_rgb(0x8a, 0x63, 0xd2),
                Color32::from_rgb(0x31, 0x9e, 0xb8),
                Color32::from_rgb(0xd1, 0xd5, 0xda),
            ],
        }
    }

    fn resolve(&self, color: Color, colors: &alacritty_terminal::term::color::Colors) -> Color32 {
        match color {
            Color::Spec(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            Color::Indexed(i) => {
                if let Some(rgb) = colors[i as usize] {
                    Color32::from_rgb(rgb.r, rgb.g, rgb.b)
                } else {
                    indexed_color(i, &self.ansi)
                }
            }
            Color::Named(named) => {
                if let Some(rgb) = colors[named as usize] {
                    return Color32::from_rgb(rgb.r, rgb.g, rgb.b);
                }
                match named {
                    NamedColor::Foreground | NamedColor::BrightForeground => self.fg,
                    NamedColor::Background => self.bg,
                    NamedColor::Cursor => self.cursor,
                    NamedColor::Black => self.ansi[0],
                    NamedColor::Red => self.ansi[1],
                    NamedColor::Green => self.ansi[2],
                    NamedColor::Yellow => self.ansi[3],
                    NamedColor::Blue => self.ansi[4],
                    NamedColor::Magenta => self.ansi[5],
                    NamedColor::Cyan => self.ansi[6],
                    NamedColor::White => self.ansi[7],
                    NamedColor::BrightBlack => self.ansi[8],
                    NamedColor::BrightRed => self.ansi[9],
                    NamedColor::BrightGreen => self.ansi[10],
                    NamedColor::BrightYellow => self.ansi[11],
                    NamedColor::BrightBlue => self.ansi[12],
                    NamedColor::BrightMagenta => self.ansi[13],
                    NamedColor::BrightCyan => self.ansi[14],
                    NamedColor::BrightWhite => self.ansi[15],
                    NamedColor::DimBlack => dim(self.ansi[0]),
                    NamedColor::DimRed => dim(self.ansi[1]),
                    NamedColor::DimGreen => dim(self.ansi[2]),
                    NamedColor::DimYellow => dim(self.ansi[3]),
                    NamedColor::DimBlue => dim(self.ansi[4]),
                    NamedColor::DimMagenta => dim(self.ansi[5]),
                    NamedColor::DimCyan => dim(self.ansi[6]),
                    NamedColor::DimWhite => dim(self.ansi[7]),
                    NamedColor::DimForeground => dim(self.fg),
                }
            }
        }
    }
}

fn dim(c: Color32) -> Color32 {
    Color32::from_rgb(
        (c.r() as u16 * 2 / 3) as u8,
        (c.g() as u16 * 2 / 3) as u8,
        (c.b() as u16 * 2 / 3) as u8,
    )
}

fn indexed_color(i: u8, ansi: &[Color32; 16]) -> Color32 {
    match i {
        0..=15 => ansi[i as usize],
        16..=231 => {
            let i = i - 16;
            let conv = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(conv(i / 36), conv((i / 6) % 6), conv(i % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            Color32::from_rgb(v, v, v)
        }
    }
}

pub struct TermViewResult {
    pub cols: usize,
    pub rows: usize,
    pub input: Vec<u8>,
    pub copy_text: Option<String>,
}

/// 터미널을 그리고 키보드/마우스 입력을 수집한다.
/// 같은 색상의 연속 셀은 하나의 텍스트 런으로 묶어 그리기 호출을 줄인다.
pub fn show_terminal(
    ui: &mut Ui,
    terminal: &mut Terminal,
    palette: &Palette,
    font_size: f32,
    focused: bool,
) -> TermViewResult {
    let available = ui.available_size();
    let font = FontId::monospace(font_size);
    let (char_w, row_h) = ui.ctx().fonts(|f| {
        let w = f.glyph_width(&font, 'M');
        (w.max(1.0), font_size * 1.25)
    });
    let cols = ((available.x / char_w).floor() as usize).max(2);
    let rows = ((available.y / row_h).floor() as usize).max(1);

    let (rect, response) = ui.allocate_exact_size(available, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, palette.bg);

    let content = terminal.term.renderable_content();
    let display_offset = content.display_offset as i32;
    let selection = terminal.selection.map(|(a, b)| order_points(a, b));

    // 셀을 런(run)으로 묶기
    struct Run {
        line: i32,
        col: usize,
        text: String,
        fg: Color32,
        bg: Color32,
        bold: bool,
        underline: bool,
        strike: bool,
    }
    let mut runs: Vec<Run> = Vec::with_capacity(rows * 4);
    for indexed in content.display_iter {
        let point = indexed.point;
        let cell = indexed.cell;
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let mut fg = palette.resolve(cell.fg, content.colors);
        let mut bg = palette.resolve(cell.bg, content.colors);
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if cell.flags.contains(Flags::DIM) {
            fg = dim(fg);
        }
        if cell.flags.contains(Flags::HIDDEN) {
            fg = bg;
        }
        let selected = selection
            .map(|(s, e)| {
                (point.line.0, point.column.0) >= (s.line.0, s.column.0)
                    && (point.line.0, point.column.0) <= (e.line.0, e.column.0)
            })
            .unwrap_or(false);
        if selected {
            bg = Color32::from_rgb(0x2d, 0x4f, 0x7a);
            fg = Color32::WHITE;
        }
        let bold = cell.flags.contains(Flags::BOLD);
        let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
        let strike = cell.flags.contains(Flags::STRIKEOUT);
        let width = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };

        let extend = runs.last().map(|r: &Run| {
            r.line == point.line.0
                && r.col + r.text.chars().count() == point.column.0
                && r.fg == fg
                && r.bg == bg
                && r.bold == bold
                && r.underline == underline
                && r.strike == strike
                && width == 1
        }) == Some(true);
        if extend {
            runs.last_mut().unwrap().text.push(cell.c);
        } else {
            let mut text = String::new();
            text.push(cell.c);
            if width == 2 {
                text.push(' ');
            }
            runs.push(Run {
                line: point.line.0,
                col: point.column.0,
                text,
                fg,
                bg,
                bold,
                underline,
                strike,
            });
        }
    }

    for run in &runs {
        let x = rect.left() + run.col as f32 * char_w;
        let y = rect.top() + (run.line + display_offset) as f32 * row_h;
        let w = run.text.chars().count() as f32 * char_w;
        if run.bg != palette.bg {
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, row_h)),
                0.0,
                run.bg,
            );
        }
        if !run.text.trim().is_empty() {
            let run_font = if run.bold {
                FontId::new(font_size, egui::FontFamily::Monospace)
            } else {
                font.clone()
            };
            painter.text(
                Pos2::new(x, y + row_h / 2.0),
                egui::Align2::LEFT_CENTER,
                &run.text,
                run_font,
                run.fg,
            );
        }
        if run.underline {
            painter.line_segment(
                [
                    Pos2::new(x, y + row_h - 2.0),
                    Pos2::new(x + w, y + row_h - 2.0),
                ],
                Stroke::new(1.0_f32, run.fg),
            );
        }
        if run.strike {
            painter.line_segment(
                [
                    Pos2::new(x, y + row_h / 2.0),
                    Pos2::new(x + w, y + row_h / 2.0),
                ],
                Stroke::new(1.0_f32, run.fg),
            );
        }
    }

    let mode = content.mode;
    let cursor = content.cursor;

    // 커서
    if cursor.shape != CursorShape::Hidden && display_offset == 0 {
        let cx = rect.left() + cursor.point.column.0 as f32 * char_w;
        let cy = rect.top() + cursor.point.line.0 as f32 * row_h;
        let blink_on = (ui.ctx().input(|i| i.time) * 2.0) as i64 % 2 == 0;
        if focused && blink_on {
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(cx, cy), Vec2::new(char_w, row_h)),
                0.0,
                palette.cursor.gamma_multiply(0.55),
            );
        } else {
            painter.rect_stroke(
                Rect::from_min_size(Pos2::new(cx, cy), Vec2::new(char_w, row_h)),
                0.0,
                Stroke::new(1.0_f32, palette.cursor),
                egui::StrokeKind::Inside,
            );
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }

    // 마우스 선택
    let term_rows = terminal.rows as i32;
    let pos_to_point = |pos: Pos2| -> Point {
        let col = (((pos.x - rect.left()) / char_w).floor() as i32).clamp(0, cols as i32 - 1);
        let line = (((pos.y - rect.top()) / row_h).floor() as i32 - display_offset)
            .clamp(-term_rows, term_rows);
        Point::new(Line(line), Column(col as usize))
    };
    if response.drag_started() {
        if let Some(pos) = response.interact_pointer_pos() {
            let p = pos_to_point(pos);
            terminal.selection = Some((p, p));
            terminal.selecting = true;
        }
    }
    if terminal.selecting && response.dragged() {
        if let (Some(pos), Some((start, _))) = (response.interact_pointer_pos(), terminal.selection) {
            terminal.selection = Some((start, pos_to_point(pos)));
        }
    }
    if response.drag_stopped() {
        terminal.selecting = false;
        if let Some((a, b)) = terminal.selection {
            if a == b {
                terminal.selection = None;
            }
        }
    }
    if response.triple_clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            terminal.select_line(pos_to_point(pos));
        }
        response.request_focus();
    } else if response.double_clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            terminal.select_word(pos_to_point(pos));
        }
        response.request_focus();
    } else if response.clicked() {
        terminal.selection = None;
        response.request_focus();
    }
    if response.secondary_clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            terminal.context_point = Some(pos_to_point(pos));
        }
        response.request_focus();
    }

    // 스크롤
    if response.hovered() {
        let scroll = ui.ctx().input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.5 {
            let lines = (scroll / row_h).round() as i32;
            if lines != 0 {
                terminal.scroll(lines);
            }
        }
    }

    // 키보드 입력
    let mut input = Vec::new();
    let mut copy_text = None;
    let mut copy_cursor_line = false;
    let mut extend_keys: Vec<egui::Key> = Vec::new();
    if focused || response.has_focus() {
        let app_cursor = mode.contains(TermMode::APP_CURSOR);
        let bracketed = mode.contains(TermMode::BRACKETED_PASTE);
        let selected = terminal.selected_text();
        ui.ctx().input(|i| {
            for event in &i.events {
                match event {
                    egui::Event::Text(text) => {
                        if !i.modifiers.ctrl && !i.modifiers.command {
                            input.extend_from_slice(text.as_bytes());
                        }
                    }
                    egui::Event::Paste(text) => {
                        if bracketed {
                            input.extend_from_slice(b"\x1b[200~");
                            input.extend_from_slice(text.as_bytes());
                            input.extend_from_slice(b"\x1b[201~");
                        } else {
                            input.extend_from_slice(text.as_bytes());
                        }
                    }
                    egui::Event::Copy => {
                        copy_text = selected.clone();
                    }
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => {
                        // Ctrl+Shift+L: 커서가 있는 줄 복사
                        if modifiers.ctrl && modifiers.shift && *key == egui::Key::L {
                            copy_cursor_line = true;
                            continue;
                        }
                        // Shift+방향키/Home/End: 키보드 선택 확장
                        if modifiers.shift
                            && !modifiers.ctrl
                            && matches!(
                                key,
                                egui::Key::ArrowLeft
                                    | egui::Key::ArrowRight
                                    | egui::Key::ArrowUp
                                    | egui::Key::ArrowDown
                                    | egui::Key::Home
                                    | egui::Key::End
                            )
                        {
                            extend_keys.push(*key);
                            continue;
                        }
                        // Ctrl+C: 선택한 텍스트가 있으면 복사, 없으면 실행 중단(^C)
                        // Ctrl+Shift+C: 복사, Ctrl+Shift+V: 붙여넣기
                        if modifiers.ctrl && *key == egui::Key::C {
                            if modifiers.shift || selected.is_some() {
                                copy_text = selected.clone();
                                continue;
                            }
                        }
                        if modifiers.ctrl && modifiers.shift && *key == egui::Key::V {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                if let Ok(text) = cb.get_text() {
                                    if bracketed {
                                        input.extend_from_slice(b"\x1b[200~");
                                        input.extend_from_slice(text.as_bytes());
                                        input.extend_from_slice(b"\x1b[201~");
                                    } else {
                                        input.extend_from_slice(text.as_bytes());
                                    }
                                }
                            }
                            continue;
                        }
                        if let Some(bytes) = key_bytes(*key, *modifiers, app_cursor) {
                            input.extend_from_slice(&bytes);
                        }
                    }
                    _ => {}
                }
            }
        });
    }

    if copy_cursor_line {
        terminal.select_line(cursor.point);
        copy_text = terminal.selected_text();
    }
    for key in extend_keys {
        let (anchor, end) = terminal
            .selection
            .unwrap_or((cursor.point, cursor.point));
        let mut line = end.line.0;
        let mut col = end.column.0 as i32;
        match key {
            egui::Key::ArrowLeft => col -= 1,
            egui::Key::ArrowRight => col += 1,
            egui::Key::ArrowUp => line -= 1,
            egui::Key::ArrowDown => line += 1,
            egui::Key::Home => col = 0,
            egui::Key::End => col = terminal.cols.saturating_sub(1) as i32,
            _ => {}
        }
        let col = col.clamp(0, terminal.cols.saturating_sub(1) as i32) as usize;
        terminal.selection = Some((anchor, Point::new(Line(line), Column(col))));
    }

    // 우클릭 메뉴: 복사 / 이 줄 복사 / 붙여넣기
    #[derive(Clone, Copy)]
    enum MenuAction {
        Copy,
        CopyLine,
        Paste,
    }
    let mut menu_action: Option<MenuAction> = None;
    let has_selection = terminal.selected_text().is_some();
    response.context_menu(|ui| {
        if ui
            .add_enabled(has_selection, egui::Button::new("복사 (Ctrl+C)"))
            .clicked()
        {
            menu_action = Some(MenuAction::Copy);
            ui.close_menu();
        }
        if ui.button("이 줄 복사").clicked() {
            menu_action = Some(MenuAction::CopyLine);
            ui.close_menu();
        }
        if ui.button("붙여넣기 (Ctrl+Shift+V)").clicked() {
            menu_action = Some(MenuAction::Paste);
            ui.close_menu();
        }
    });
    match menu_action {
        Some(MenuAction::Copy) => {
            copy_text = terminal.selected_text();
        }
        Some(MenuAction::CopyLine) => {
            let point = terminal.context_point.unwrap_or(cursor.point);
            terminal.select_line(point);
            copy_text = terminal.selected_text();
        }
        Some(MenuAction::Paste) => {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                if let Ok(text) = cb.get_text() {
                    if mode.contains(TermMode::BRACKETED_PASTE) {
                        input.extend_from_slice(b"\x1b[200~");
                        input.extend_from_slice(text.as_bytes());
                        input.extend_from_slice(b"\x1b[201~");
                    } else {
                        input.extend_from_slice(text.as_bytes());
                    }
                }
            }
        }
        None => {}
    }

    TermViewResult {
        cols,
        rows,
        input,
        copy_text,
    }
}

fn key_bytes(key: egui::Key, modifiers: egui::Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    use egui::Key;
    // Ctrl+문자
    if modifiers.ctrl && !modifiers.shift {
        let c = match key {
            Key::A => Some(1),
            Key::B => Some(2),
            Key::C => Some(3),
            Key::D => Some(4),
            Key::E => Some(5),
            Key::F => Some(6),
            Key::G => Some(7),
            Key::H => Some(8),
            Key::I => Some(9),
            Key::J => Some(10),
            Key::K => Some(11),
            Key::L => Some(12),
            Key::M => Some(13),
            Key::N => Some(14),
            Key::O => Some(15),
            Key::P => Some(16),
            Key::Q => Some(17),
            Key::R => Some(18),
            Key::S => Some(19),
            Key::T => Some(20),
            Key::U => Some(21),
            Key::V => Some(22),
            Key::W => Some(23),
            Key::X => Some(24),
            Key::Y => Some(25),
            Key::Z => Some(26),
            Key::OpenBracket => Some(27),
            Key::Backslash => Some(28),
            Key::CloseBracket => Some(29),
            _ => None,
        };
        if let Some(c) = c {
            return Some(vec![c]);
        }
    }
    let seq: &[u8] = match key {
        Key::Enter => b"\r",
        Key::Backspace => b"\x7f",
        Key::Tab => {
            if modifiers.shift {
                b"\x1b[Z"
            } else {
                b"\t"
            }
        }
        Key::Escape => b"\x1b",
        Key::ArrowUp => {
            if app_cursor {
                b"\x1bOA"
            } else {
                b"\x1b[A"
            }
        }
        Key::ArrowDown => {
            if app_cursor {
                b"\x1bOB"
            } else {
                b"\x1b[B"
            }
        }
        Key::ArrowRight => {
            if app_cursor {
                b"\x1bOC"
            } else {
                b"\x1b[C"
            }
        }
        Key::ArrowLeft => {
            if app_cursor {
                b"\x1bOD"
            } else {
                b"\x1b[D"
            }
        }
        Key::Home => b"\x1b[H",
        Key::End => b"\x1b[F",
        Key::PageUp => b"\x1b[5~",
        Key::PageDown => b"\x1b[6~",
        Key::Delete => b"\x1b[3~",
        Key::Insert => b"\x1b[2~",
        Key::F1 => b"\x1bOP",
        Key::F2 => b"\x1bOQ",
        Key::F3 => b"\x1bOR",
        Key::F4 => b"\x1bOS",
        Key::F5 => b"\x1b[15~",
        Key::F6 => b"\x1b[17~",
        Key::F7 => b"\x1b[18~",
        Key::F8 => b"\x1b[19~",
        Key::F9 => b"\x1b[20~",
        Key::F10 => b"\x1b[21~",
        Key::F11 => b"\x1b[23~",
        Key::F12 => b"\x1b[24~",
        _ => return None,
    };
    Some(seq.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_and_selection() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut term = Terminal::new(20, 5, 100, EventProxy { tx });
        term.feed(b"hello\r\n\x1b[31mred\x1b[0m world");
        term.selection = Some((Point::new(Line(0), Column(0)), Point::new(Line(0), Column(4))));
        assert_eq!(term.selected_text().as_deref(), Some("hello"));
        term.select_line(Point::new(Line(1), Column(2)));
        assert_eq!(term.selected_text().as_deref(), Some("red world"));
        term.select_word(Point::new(Line(1), Column(5)));
        assert_eq!(term.selected_text().as_deref(), Some("world"));
        assert!(term.resize(40, 10));
        assert!(!term.resize(40, 10));
    }

    #[test]
    fn key_mapping() {
        assert_eq!(
            key_bytes(egui::Key::C, egui::Modifiers::CTRL, false),
            Some(vec![3])
        );
        assert_eq!(
            key_bytes(egui::Key::ArrowUp, egui::Modifiers::NONE, true),
            Some(b"\x1bOA".to_vec())
        );
    }
}
