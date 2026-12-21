//! Rysowanie i obsługa wejścia menedżera schowka.
//!
//! Układ liczymy w jednym miejscu ([`layout`]), więc trafienia klawiszy i myszy
//! nie mogą się rozjechać z pikselami. Lista jest przycinana do prostokąta,
//! dzięki czemu przewijanie nie rysuje wierszy na pasku tytułu.

use libluna_core::style::weight;
use libluna_core::{
    ButtonState, Event, Insets, KeyEvent, Point, PointerButton, Rect, Size, Theme, WindowEvent,
};
use libluna_i18n::LunaI18n;
#[cfg(test)]
use libluna_render::TextEngine;
use libluna_render::{Scene, TextLayout};
use libluna_widgets::{
    centered_modal, edge_scrollbar_viewport, hover_fill, paint_close_button, paint_glass_card,
    paint_inner_surface, paint_modal_card, paint_overlay_scrollbar, scrollbar_hover_at, Button,
    ButtonVariant, ControlsSide, HeaderBar, IconButton, IconName, IconTile, PaintCtx, Toolbar,
    ToolbarState, WindowControl,
};

use crate::app::{App, Hit};

/// Wysokość wiersza listy (wspólna z przewijaniem i trafieniami).
pub const ROW_HEIGHT: f64 = 58.0;

const FOOTER_HEIGHT: f64 = 32.0;
const MARGIN: f64 = 14.0;
const LIST_PAD: f64 = 8.0;
const ROW_GAP: f64 = 6.0;
const PIN_BUTTON: f64 = 26.0;
/// Ile znaków pierwszego wiersza bierzemy do podglądu.
///
/// Wpis może mieć megabajty (długi log, cały plik) — do wiersza i tak zmieści
/// się kilkadziesiąt znaków, więc czytanie dalej tylko marnuje pamięć.
const PREVIEW_CHARS: usize = 400;
/// Od ilu linii przestajemy liczyć (etykieta „{n} linii” jest poglądowa).
const MAX_COUNTED_LINES: usize = 10_000;

// Keysyms XKB.
const KEY_ESCAPE: u32 = 0xff1b;
const KEY_RETURN: u32 = 0xff0d;
const KEY_KP_ENTER: u32 = 0xff8d;
const KEY_BACKSPACE: u32 = 0xff08;
const KEY_DELETE: u32 = 0xffff;
const KEY_UP: u32 = 0xff52;
const KEY_DOWN: u32 = 0xff54;
const KEY_LEFT: u32 = 0xff51;
const KEY_RIGHT: u32 = 0xff53;
const KEY_HOME: u32 = 0xff50;
const KEY_END: u32 = 0xff57;
const KEY_PAGE_UP: u32 = 0xff55;
const KEY_PAGE_DOWN: u32 = 0xff56;
const KEY_F1: u32 = 0xffbe;
const KEY_F: u32 = 0x66;
const KEY_P: u32 = 0x70;
const KEY_Q: u32 = 0x71;

struct Layout {
    header: Rect,
    /// Obszar paska tytułu oddany paskowi narzędzi (bez kontrolek okna).
    toolbar: Rect,
    search: Rect,
    list: Rect,
    footer: Rect,
}

fn clipboard_toolbar(app: &App) -> Toolbar {
    Toolbar::new()
        .icon(IconName::Document)
        .title(app.tr("Clipboard"))
}

fn layout(app: &App, size: Size, theme: &Theme, text: &dyn TextLayout) -> Layout {
    let header = Rect::from_xywh(0.0, 0.0, size.width, theme.metrics.headerbar.height);
    let content = HeaderBar::new()
        .controls(ControlsSide::Right)
        .controls_layout(header, theme)
        .content;
    let toolbar = clipboard_toolbar(app);
    let _ = toolbar.layout(content, theme, text);

    let footer = Rect::from_xywh(0.0, size.height - FOOTER_HEIGHT, size.width, FOOTER_HEIGHT);
    let search_h = app.search.height(theme);
    let search = Rect::from_xywh(
        MARGIN,
        header.bottom() + 10.0,
        (size.width - 2.0 * MARGIN).max(0.0),
        search_h,
    );
    let top = search.bottom() + 10.0;
    let bottom = (footer.y() - 8.0).max(top);
    let list = Rect::from_xywh(
        MARGIN,
        top,
        (size.width - 2.0 * MARGIN).max(0.0),
        (bottom - top).max(0.0),
    );
    Layout {
        header,
        toolbar: content,
        search,
        list,
        footer,
    }
}

/// „teraz”, „5 min temu”, „1 godz. temu”, „3 dni temu” (z liczbą pojedynczą).
pub fn format_age(secs: u64, i18n: &LunaI18n) -> String {
    if secs < 60 {
        return i18n.tr("just now").to_owned();
    }
    if secs < 3_600 {
        let n = secs / 60;
        return if n == 1 {
            i18n.tr("1 min ago").to_owned()
        } else {
            i18n.tr_args("{n} min ago", &[("n", &n.to_string())])
        };
    }
    if secs < 86_400 {
        let n = secs / 3_600;
        return if n == 1 {
            i18n.tr("1 h ago").to_owned()
        } else {
            i18n.tr_args("{n} h ago", &[("n", &n.to_string())])
        };
    }
    let n = secs / 86_400;
    if n == 1 {
        i18n.tr("1 d ago").to_owned()
    } else {
        i18n.tr_args("{n} d ago", &[("n", &n.to_string())])
    }
}

/// Jedna linia podglądu: pierwsza niepusta linia, bez znaków sterujących.
///
/// Czytamy tylko pierwsze [`MAX_COUNTED_LINES`] linii i pierwsze
/// [`PREVIEW_CHARS`] znaków — reszta nie ma szans się zmieścić.
fn preview_line(text: &str) -> String {
    let line = text
        .lines()
        .take(64)
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim();
    line.chars()
        .take(PREVIEW_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Liczba niepustych linii, ograniczona do [`MAX_COUNTED_LINES`].
fn count_lines(text: &str) -> usize {
    text.lines()
        .take(MAX_COUNTED_LINES)
        .filter(|line| !line.trim().is_empty())
        .count()
}

pub fn paint(app: &mut App, scene: &mut Scene, size: Size, theme: &Theme, text: &dyn TextLayout) {
    app.hits.clear();
    let mut ctx = PaintCtx::new(scene, theme, text);

    ctx.scene.fill_rect(
        Rect::from_xywh(0.0, 0.0, size.width, size.height),
        theme.colors.window_bg,
    );

    let lay = layout(app, size, theme, text);
    app.viewport = (lay.list.height() - 2.0 * LIST_PAD).max(0.0);
    app.clamp_scroll();

    let header = HeaderBar::new().controls(ControlsSide::Right);
    header.paint(&mut ctx, lay.header, app.controls_hover);
    let toolbar = clipboard_toolbar(app);
    toolbar.paint(&mut ctx, lay.toolbar, ToolbarState::pointer(app.pointer));

    app.search.paint(&mut ctx, lay.search);
    paint_list(app, &mut ctx, &lay);
    paint_footer(app, &mut ctx, &lay);

    if app.about {
        paint_about(app, &mut ctx, size);
    }
}

fn paint_list(app: &mut App, ctx: &mut PaintCtx, lay: &Layout) {
    let theme = *ctx.theme;
    if app.visible.is_empty() {
        paint_empty(app, ctx, lay.list);
        return;
    }
    paint_glass_card(ctx, lay.list, theme.radius.large);
    let inner = lay.list.deflate(Insets::splat(LIST_PAD));
    ctx.scene.push_clip_rounded(inner, theme.radius.medium);
    // Kopia indeksów: `paint_row` potrzebuje `&mut App` (gwiazdka dopisuje trafienia).
    let rows: Vec<(usize, usize)> = app.visible.iter().copied().enumerate().collect();
    for (row, entry_index) in rows {
        let top = inner.y() + row as f64 * ROW_HEIGHT - app.scroll;
        let rect = Rect::from_xywh(
            inner.x(),
            top,
            inner.width(),
            (ROW_HEIGHT - ROW_GAP).max(0.0),
        );
        if rect.bottom() < inner.y() || rect.y() > inner.bottom() {
            continue;
        }
        paint_row(app, ctx, rect, row, entry_index);
    }
    ctx.scene.pop_clip();

    paint_scrollbar(app, ctx, lay);
}

fn paint_row(app: &mut App, ctx: &mut PaintCtx, rect: Rect, row: usize, entry_index: usize) {
    let theme = *ctx.theme;
    let selected = row == app.selected;
    let hovered = app.hover == Some(row);
    // Bierzemy tylko to, czego potrzebuje wiersz — kopiowanie całego wpisu
    // na każdą klatkę przy dużym schowku było marnotrawstwem pamięci.
    let Some((pinned, preview, lines, age)) = app.history.entries.get(entry_index).map(|entry| {
        (
            entry.pinned,
            preview_line(&entry.text),
            count_lines(&entry.text),
            app.age_label(entry),
        )
    }) else {
        return;
    };

    paint_inner_surface(ctx, rect, theme.radius.medium);
    if selected {
        ctx.scene.fill_rounded_rect(
            rect,
            theme.radius.medium,
            theme.colors.accent.scale_alpha(0.16),
        );
        ctx.scene.stroke_rounded_rect(
            rect,
            theme.radius.medium,
            1.0,
            theme.colors.accent.scale_alpha(0.55),
        );
        ctx.scene.fill_rounded_rect(
            Rect::from_xywh(
                rect.x() + 4.0,
                rect.y() + 9.0,
                3.0,
                (rect.height() - 18.0).max(0.0),
            ),
            2.0,
            theme.colors.accent,
        );
    } else if hovered {
        ctx.scene
            .fill_rounded_rect(rect, theme.radius.medium, hover_fill(&theme));
    }

    let tile = Rect::from_xywh(rect.x() + 10.0, rect.center().y - 15.0, 30.0, 30.0);
    let tile_style = if selected {
        IconTile::new(IconName::Document).accent()
    } else {
        IconTile::new(IconName::Document).neutral()
    };
    tile_style.paint(ctx, tile);

    // Przypięty wpis dostaje gwiazdkę; klik w nią odpina/przypina.
    let pin_rect = Rect::from_xywh(
        rect.right() - 8.0 - PIN_BUTTON,
        rect.center().y - PIN_BUTTON / 2.0,
        PIN_BUTTON,
        PIN_BUTTON,
    );
    let pin_hovered = app.pointer.is_some_and(|p| pin_rect.contains(p));
    app.hits.push((Hit::Pin(entry_index), pin_rect));
    if pinned || hovered || selected || pin_hovered {
        let mut button = IconButton::new(IconName::Star)
            .active(pinned)
            .filled(pinned);
        button.set_hovered(pin_hovered);
        button.paint(ctx, pin_rect);
    }

    let age_width = age
        .as_deref()
        .map(|label| ctx.measure(label, theme.typography.caption.size, weight::NORMAL) + 12.0)
        .unwrap_or(0.0);

    let text_left = tile.right() + 10.0;
    let text_width = (pin_rect.x() - 8.0 - text_left).max(0.0);
    let line = if preview.is_empty() {
        app.tr("(empty)")
    } else {
        preview
    };
    let body_size = theme.typography.body.size;
    let text_y = rect.y() + rect.height() * 0.36;
    let text_weight = if selected {
        weight::MEDIUM
    } else {
        weight::NORMAL
    };

    ctx.label_left(
        text_left,
        text_y,
        &fit(
            &line,
            (text_width - age_width).max(40.0),
            body_size,
            text_weight,
            ctx.text,
        ),
        body_size,
        text_weight,
        theme.colors.text,
    );
    if let Some(age) = age {
        ctx.label_right(
            pin_rect.x() - 6.0,
            text_y,
            &age,
            theme.typography.caption.size,
            weight::NORMAL,
            theme.colors.dim_text,
        );
    }
    if lines > 1 {
        let more = app.tr_args("{n} lines", &[("n", &lines.to_string())]);
        ctx.label_left(
            text_left,
            rect.y() + rect.height() * 0.72,
            &more,
            theme.typography.caption.size,
            weight::NORMAL,
            theme.colors.dim_text,
        );
    }
}

fn paint_scrollbar(app: &App, ctx: &mut PaintCtx, lay: &Layout) {
    let viewport = (lay.list.height() - 2.0 * LIST_PAD).max(0.0);
    let content = app.visible.len() as f64 * ROW_HEIGHT;
    if content <= viewport {
        return;
    }
    let track = edge_scrollbar_viewport(lay.list, lay.list, ctx.theme);
    let hovered = app
        .pointer
        .is_some_and(|p| scrollbar_hover_at(track, p, ctx.theme));
    paint_overlay_scrollbar(ctx, track, app.scroll, content, hovered);
}

fn paint_empty(app: &App, ctx: &mut PaintCtx, list: Rect) {
    let theme = *ctx.theme;
    paint_glass_card(ctx, list, theme.radius.large);
    ctx.scene
        .stroke_rounded_rect(list, theme.radius.large, 1.0, theme.colors.border);
    let center = Point::new(list.center().x, list.center().y - 18.0);
    let tile = Rect::from_xywh(center.x - 28.0, center.y - 28.0, 56.0, 56.0);
    IconTile::new(IconName::Document).accent().paint(ctx, tile);
    ctx.label_center(
        center.x,
        center.y + 48.0,
        &fit(
            &app.tr("The clipboard is empty"),
            (list.width() - 32.0).max(0.0),
            theme.typography.body.size,
            weight::MEDIUM,
            ctx.text,
        ),
        theme.typography.heading.size,
        weight::BOLD,
        theme.colors.text,
    );
    ctx.label_center(
        center.x,
        center.y + 74.0,
        &fit(
            &app.tr("Copy something and it will show up here"),
            (list.width() - 32.0).max(0.0),
            theme.typography.caption.size,
            weight::NORMAL,
            ctx.text,
        ),
        theme.typography.body.size,
        weight::NORMAL,
        theme.colors.dim_text,
    );
}

fn paint_footer(app: &mut App, ctx: &mut PaintCtx, lay: &Layout) {
    let theme = *ctx.theme;
    let label = match &app.toast {
        Some((message, _)) => message.clone(),
        None if app.visible.is_empty() => String::new(),
        None => app.tr_args("{n} entries", &[("n", &app.visible.len().to_string())]),
    };
    let color = if app.toast.is_some() {
        theme.colors.accent
    } else {
        theme.colors.dim_text
    };
    ctx.label_left(
        MARGIN,
        lay.footer.center().y,
        &label,
        theme.typography.caption.size,
        weight::NORMAL,
        color,
    );
    let hint = format!("{}  ·  {}", app.tr("Enter copies"), app.tr("Ctrl+P pins"));
    // Podpowiedź chowamy, gdy zabraknie miejsca — inaczej nachodzi na licznik.
    let cap = theme.typography.caption.size;
    let left_width = ctx.measure(&label, cap, weight::NORMAL);
    let hint_width = ctx.measure(&hint, cap, weight::NORMAL);
    if lay.footer.width() - 2.0 * MARGIN - left_width - 12.0 >= hint_width {
        ctx.label_right(
            lay.footer.right() - MARGIN,
            lay.footer.center().y,
            &hint,
            cap,
            weight::NORMAL,
            theme.colors.dim_text.scale_alpha(0.8),
        );
    }
}

fn about_rect(size: Size) -> Rect {
    centered_modal(size, 400.0, 344.0)
}

fn paint_about(app: &mut App, ctx: &mut PaintCtx, size: Size) {
    let theme = *ctx.theme;
    let card = about_rect(size);
    paint_modal_card(ctx, size, 400.0, 344.0);
    let close = Rect::from_xywh(card.right() - 20.0 - 28.0, card.y() + 18.0, 28.0, 28.0);
    paint_close_button(ctx, close, app.pointer.is_some_and(|p| close.contains(p)));
    app.hits.push((Hit::CloseAbout, close));

    let center = card.center();
    let icon_rect = Rect::from_xywh(center.x - 32.0, card.y() + 30.0, 64.0, 64.0);
    IconTile::new(IconName::Document)
        .accent()
        .paint(ctx, icon_rect);
    ctx.label_center(
        center.x,
        card.y() + 122.0,
        &app.tr("Clipboard"),
        theme.typography.title.size,
        weight::BOLD,
        theme.colors.text,
    );
    ctx.label_center(
        center.x,
        card.y() + 144.0,
        &format!("{} {}", app.tr("Version"), env!("CARGO_PKG_VERSION")),
        theme.typography.caption.size,
        weight::NORMAL,
        theme.colors.dim_text,
    );
    let text_w = (card.width() - 64.0).max(160.0);
    let text_x = center.x - text_w / 2.0;
    ctx.paragraph(
        Rect::from_xywh(text_x, card.y() + 166.0, text_w, 44.0),
        &app.tr("Clipboard history stays on this computer"),
        theme.typography.body.size,
        theme.typography.body.line_height,
        weight::NORMAL,
        theme.colors.text,
        2,
    );
    ctx.paragraph(
        Rect::from_xywh(text_x, card.y() + 212.0, text_w, 48.0),
        &app.tr("Stored in ~/.config/luna/clipboard.conf (mode 0600)"),
        theme.typography.caption.size,
        theme.typography.caption.line_height,
        weight::NORMAL,
        theme.colors.dim_text,
        3,
    );
    ctx.label_center(
        center.x,
        card.y() + 268.0,
        "© 2026 Luna Project · GPL-3.0-or-later",
        theme.typography.caption.size,
        weight::NORMAL,
        theme.colors.accent,
    );

    let button = Button::new(app.tr("Close dialog")).variant(ButtonVariant::Suggested);
    let width = button.width(ctx.text, &theme).max(110.0);
    let height = button.height(&theme).max(36.0);
    let rect = Rect::from_xywh(
        center.x - width / 2.0,
        card.bottom() - 20.0 - height,
        width,
        height,
    );
    app.hits.push((Hit::CloseAbout, rect));
    let mut button = button;
    button.set_hovered(app.pointer.is_some_and(|p| rect.contains(p)));
    button.paint(ctx, rect);
}

/// Skraca napis wielokropkiem do `max_width`.
fn fit(text: &str, max_width: f64, size: f64, weight: u16, engine: &dyn TextLayout) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    if engine.measure(text, size, weight).width <= max_width {
        return text.to_owned();
    }
    let dots = "…";
    let dots_w = engine.measure(dots, size, weight).width;
    let mut out = String::new();
    for ch in text.chars() {
        let mut probe = out.clone();
        probe.push(ch);
        if engine.measure(&probe, size, weight).width + dots_w > max_width {
            break;
        }
        out = probe;
    }
    out.push('…');
    out
}

fn row_at(app: &App, lay: &Layout, point: Point) -> Option<usize> {
    if !lay.list.contains(point) {
        return None;
    }
    let offset = point.y - (lay.list.y() + LIST_PAD) + app.scroll;
    if offset < 0.0 {
        return None;
    }
    let index = (offset / ROW_HEIGHT).floor() as usize;
    (index < app.visible.len()).then_some(index)
}

pub fn handle_events(
    app: &mut App,
    events: &[Event],
    size: Size,
    theme: &Theme,
    text: &dyn TextLayout,
) {
    let lay = layout(app, size, theme, text);
    app.viewport = (lay.list.height() - 2.0 * LIST_PAD).max(0.0);
    app.clamp_scroll();
    let header = HeaderBar::new().controls(ControlsSide::Right);
    app.search.set_focused(true);

    for event in events {
        if crate::app::handle_event(app, event) {
            continue;
        }
        match event {
            Event::PointerMotion { position, .. } => {
                // Przeciągnięcie rozpoczęte w polu filtra przesuwa okno.
                if app.search.take_window_drag(*position, 5.0) {
                    app.pending_move = true;
                }
                app.pointer = Some(*position);
                app.hover = row_at(app, &lay, *position);
                app.controls_hover = header.control_at(lay.header, theme, *position);
                app.search
                    .set_hover_clear(app.search.clear_at(lay.search, theme, *position));
            }
            Event::PointerLeave => {
                app.pointer = None;
                app.hover = None;
                app.controls_hover = None;
                app.search.set_hover_clear(false);
            }
            Event::PointerButton(button)
                if button.state == ButtonState::Pressed && button.button == PointerButton::Left =>
            {
                app.search.cancel_drag();
                if let Some(control) = header.control_at(lay.header, theme, button.position) {
                    match control {
                        WindowControl::Minimize => app.pending_minimize = true,
                        WindowControl::Maximize => app.pending_maximize = true,
                        WindowControl::Close => app.pending_close = true,
                    }
                    continue;
                }
                // Przyciski (gwiazdka, „Zamknij” w oknie O aplikacji) mają
                // pierwszeństwo przed wierszem pod nimi.
                // „×” w polu filtra: czyści frazę, nie ruszając listy.
                if !app.about && app.search.clear_at(lay.search, theme, button.position) {
                    app.search.clear();
                    app.recompute();
                    continue;
                }
                // Pole filtra jedzie w pasku tytułu: klik w nie ustawia kursor
                // i nie zaczyna przeciągania okna.
                //
                // The filter is part of the title bar: clicking it places the
                // caret instead of starting a window move.
                if !app.about && app.search.contains(lay.search, button.position) {
                    app.search.set_focused(true);
                    let _ = app.search.place_cursor(
                        lay.search,
                        theme,
                        text,
                        button.position,
                        button.modifiers.shift,
                    );
                    // Klik zostaje klikiem; dopiero ruch zamieni go w przeciąganie.
                    app.search.begin_drag(button.position);
                    continue;
                }
                let hit = app
                    .hits
                    .iter()
                    .rev()
                    .find(|(_, rect)| rect.contains(button.position))
                    .map(|(hit, _)| *hit);
                match hit {
                    Some(Hit::Pin(index)) => {
                        app.history.toggle_pin(index);
                        app.dirty = true;
                    }
                    Some(Hit::CloseAbout) => app.about = false,
                    Some(Hit::Remove(_)) => {}
                    None => {
                        if app.about {
                            // Klik poza kartą zamyka okno „O aplikacji”.
                            if !about_rect(size).contains(button.position) {
                                app.about = false;
                            }
                            continue;
                        }
                        if let Some(row) = row_at(app, &lay, button.position) {
                            app.selected = row;
                            app.ensure_visible();
                            if app.register_click(row) {
                                app.copy_selected();
                            }
                        } else if lay.header.contains(button.position) {
                            app.pending_move = true;
                        }
                    }
                }
            }
            Event::PointerButton(button) if button.state == ButtonState::Released => {
                app.search.cancel_drag();
            }
            Event::Scroll(scroll) => {
                app.scroll -= scroll.dy;
                app.clamp_scroll();
            }
            Event::Key(key) if key.state == ButtonState::Pressed => {
                handle_key(app, key, &lay);
            }
            Event::Window(WindowEvent::Focused(true)) => {
                app.search.set_focused(true);
            }
            _ => {}
        }
    }
}

fn handle_key(app: &mut App, key: &KeyEvent, lay: &Layout) {
    let ctrl = key.modifiers.ctrl;
    match key.keysym {
        KEY_ESCAPE => {
            if app.about {
                app.about = false;
            } else if !app.search.is_empty() {
                app.search.clear();
                app.recompute();
            } else {
                app.pending_close = true;
            }
        }
        KEY_RETURN | KEY_KP_ENTER if !app.about => app.copy_selected(),
        KEY_F1 => app.about = !app.about,
        KEY_DELETE if !app.about => app.remove_selected(),
        KEY_UP => app.move_selection(-1),
        KEY_DOWN => app.move_selection(1),
        KEY_PAGE_UP => {
            let page = (((lay.list.height() - 2.0 * LIST_PAD).max(ROW_HEIGHT)) / ROW_HEIGHT)
                .floor()
                .max(1.0) as i32;
            app.move_selection(-page);
        }
        KEY_PAGE_DOWN => {
            let page = (((lay.list.height() - 2.0 * LIST_PAD).max(ROW_HEIGHT)) / ROW_HEIGHT)
                .floor()
                .max(1.0) as i32;
            app.move_selection(page);
        }
        // `Ctrl+Home`/`Ctrl+End` skaczą na początek/koniec listy, a samo
        // `Home`/`End` porusza kursorem w polu filtra (jak w każdym polu tekstowym).
        KEY_HOME if ctrl => app.select_first(),
        KEY_END if ctrl => app.select_last(),
        KEY_HOME => app.search.home(),
        KEY_END => app.search.end(),
        KEY_BACKSPACE => {
            app.search.backspace();
            app.recompute();
        }
        KEY_LEFT => app.search.move_left(),
        KEY_RIGHT => app.search.move_right(),
        KEY_F if ctrl => {
            app.search.set_text("");
            app.recompute();
        }
        KEY_P if ctrl => app.toggle_pin(),
        KEY_Q if ctrl => app.pending_close = true,
        _ => {
            // Wpisywanie do pola filtra. Wcześniej klawiatura obsługiwała tylko
            // strzałki i skróty, więc pisanie nie robiło nic.
            // AltGr (`level3`) bywa zgłaszany jako ctrl+alt — nie blokujemy go,
            // żeby dało się wpisać ą/ć/ę/ł/ń/ó/ś/ź/ż.
            let plain = (!ctrl && !key.modifiers.logo) || key.modifiers.level3;
            if plain {
                if let Some(text) = &key.text {
                    if !text.is_empty() && !text.chars().any(char::is_control) {
                        app.search.insert_str(text);
                        app.recompute();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::History;
    use libluna_core::{Modifiers, PointerEvent};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn test_i18n() -> Rc<RefCell<LunaI18n>> {
        Rc::new(RefCell::new(crate::i18n::new("en")))
    }

    fn app_with(texts: &[&str]) -> App {
        let mut app = App::launch(test_i18n());
        app.history = History::default();
        for (index, text) in texts.iter().enumerate() {
            app.history.push_at(text, index as u64 + 1);
        }
        app.recompute();
        app
    }

    #[test]
    fn typing_filters_the_list_through_key_events() {
        let mut app = app_with(&["cargo test", "git status"]);
        let lay = layout(
            &app,
            Size::new(460.0, 560.0),
            &Theme::dark(),
            &TextEngine::none(),
        );
        for ch in ["g", "i", "t"] {
            let key = KeyEvent {
                keysym: ch.chars().next().unwrap_or_default() as u32,
                keycode: 0,
                text: Some(ch.to_owned()),
                state: ButtonState::Pressed,
                modifiers: libluna_core::Modifiers::NONE,
                repeat: false,
            };
            handle_key(&mut app, &key, &lay);
        }
        assert_eq!(app.search.text(), "git");
        assert_eq!(app.visible.len(), 1, "filtr zawęża listę do jednego wpisu");
    }

    #[test]
    fn typing_with_ctrl_does_not_insert_text() {
        let mut app = app_with(&["cargo test"]);
        let lay = layout(
            &app,
            Size::new(460.0, 560.0),
            &Theme::dark(),
            &TextEngine::none(),
        );
        let mut modifiers = libluna_core::Modifiers::NONE;
        modifiers.ctrl = true;
        let key = KeyEvent {
            keysym: 'v' as u32,
            keycode: 0,
            text: Some("v".to_owned()),
            state: ButtonState::Pressed,
            modifiers,
            repeat: false,
        };
        handle_key(&mut app, &key, &lay);
        assert!(app.search.is_empty(), "Ctrl+V to nie tekst do filtra");
    }

    #[test]
    fn clicking_the_clear_button_empties_the_filter() {
        let theme = Theme::dark();
        let text = TextEngine::system();
        let size = Size::new(460.0, 560.0);
        let mut app = app_with(&["cargo test", "git status"]);
        app.search.set_text("git");
        app.recompute();
        assert_eq!(app.visible.len(), 1);

        let lay = layout(&app, size, &theme, &text);
        let clear = app.search.clear_rect(lay.search, &theme).center();
        let click = Event::PointerButton(PointerEvent {
            position: clear,
            button: PointerButton::Left,
            state: ButtonState::Pressed,
            modifiers: Modifiers::NONE,
        });
        handle_events(&mut app, &[click], size, &theme, &text);

        assert!(app.search.is_empty(), "„×” czyści frazę");
        assert_eq!(app.visible.len(), 2, "lista wraca do pełnej historii");
    }

    #[test]
    fn dragging_the_search_field_moves_the_window() {
        let theme = Theme::dark();
        let text = TextEngine::none();
        let size = Size::new(460.0, 560.0);
        let mut app = app_with(&["cargo test"]);
        let lay = layout(&app, size, &theme, &text);
        let start = lay.search.center();

        let press = Event::PointerButton(PointerEvent {
            position: start,
            button: PointerButton::Left,
            state: ButtonState::Pressed,
            modifiers: libluna_core::Modifiers::NONE,
        });
        handle_events(&mut app, &[press], size, &theme, &text);
        assert!(!app.pending_move, "klik bez ruchu nie przesuwa okna");

        let jitter = Event::PointerMotion {
            position: Point::new(start.x + 2.0, start.y),
            modifiers: libluna_core::Modifiers::NONE,
        };
        handle_events(&mut app, &[jitter], size, &theme, &text);
        assert!(!app.pending_move, "mały ruch to nadal klik");

        let drag = Event::PointerMotion {
            position: Point::new(start.x + 12.0, start.y),
            modifiers: libluna_core::Modifiers::NONE,
        };
        handle_events(&mut app, &[drag], size, &theme, &text);
        assert!(app.pending_move, "przeciągnięcie z pola przesuwa okno");
    }

    #[test]
    fn age_labels_switch_units() {
        let i18n = test_i18n();
        let i18n = i18n.borrow();
        assert_eq!(format_age(5, &i18n), i18n.tr("just now").to_owned());
        assert!(format_age(600, &i18n).contains('1'));
        assert!(format_age(7_200, &i18n).contains('2'));
        assert!(format_age(3 * 86_400, &i18n).contains('3'));
        // Liczba pojedyncza ma własne tłumaczenie („1 dzień temu”, nie „1 dni”).
        assert_eq!(format_age(60, &i18n), i18n.tr("1 min ago").to_owned());
        assert_eq!(format_age(3_600, &i18n), i18n.tr("1 h ago").to_owned());
        assert_eq!(format_age(86_400, &i18n), i18n.tr("1 d ago").to_owned());
    }

    #[test]
    fn preview_uses_first_non_empty_line_without_control_characters() {
        assert_eq!(preview_line("\n\n  pierwsza \n druga"), "pierwsza");
        assert_eq!(preview_line("a\tb"), "a b");
        assert_eq!(preview_line("   "), "");
    }

    #[test]
    fn row_hit_testing_accounts_for_scrolling() {
        let app = app_with(&["a", "b", "c"]);
        let theme = Theme::light();
        let text = TextEngine::system();
        let lay = layout(&app, Size::new(400.0, 600.0), &theme, &text);
        let point = Point::new(40.0, lay.list.y() + ROW_HEIGHT * 1.5);
        assert_eq!(row_at(&app, &lay, point), Some(1));
        // Poza listą (np. na pasku tytułu) nic nie trafiamy.
        assert_eq!(row_at(&app, &lay, Point::new(40.0, 4.0)), None);
        let _ = text;
    }

    #[test]
    fn double_click_is_detected_only_on_the_same_row() {
        let mut app = app_with(&["a", "b"]);
        assert!(!app.register_click(0));
        assert!(app.register_click(0));
        assert!(!app.register_click(1));
    }
}

#[cfg(test)]
mod preview_tests {
    use super::{count_lines, preview_line, MAX_COUNTED_LINES, PREVIEW_CHARS};

    #[test]
    fn preview_is_bounded_and_strips_control_characters() {
        let long = "x".repeat(PREVIEW_CHARS * 3);
        assert_eq!(preview_line(&long).chars().count(), PREVIEW_CHARS);
        assert_eq!(preview_line("\n\n  hello\tworld  "), "hello world");
        assert_eq!(preview_line(""), "");
    }

    #[test]
    fn line_count_stops_at_the_cap() {
        let text = "a\n".repeat(MAX_COUNTED_LINES + 500);
        assert_eq!(count_lines(&text), MAX_COUNTED_LINES);
        assert_eq!(count_lines("a\n\nb\n"), 2);
    }
}

#[cfg(test)]
mod input_contract_tests {
    use super::*;
    use crate::history::History;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn event_text_is_ignored_because_keys_already_carry_text() {
        // Platforma wysyła i `KeyEvent.text`, i `Event::Text`. Schowek czyta
        // pierwsze źródło — obsługa obu dublowałaby znaki.
        let i18n = Rc::new(RefCell::new(crate::i18n::new("en")));
        let mut app = App::launch(i18n);
        app.history = History::default();
        app.history.push_at("cargo test", 1);
        app.recompute();
        let size = Size::new(460.0, 560.0);
        let theme = Theme::dark();
        let text = TextEngine::none();
        handle_events(
            &mut app,
            &[Event::Text("git".to_owned())],
            size,
            &theme,
            &text,
        );
        assert!(app.search.is_empty(), "Event::Text jest ignorowane");
    }
}
