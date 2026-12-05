//! Floating playlist panel on the right side of the window.

use std::path::PathBuf;

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Id, Layout, Margin, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, UiBuilder, pos2, vec2,
};
use egui_phosphor::regular as icon;

use super::context_menu::FileAction;
use super::widgets::{icon_button, icon_button_ex, icon_font};
use crate::playlist::Repeat;
use crate::theme::{color, panel_shadow, size};

#[derive(Debug)]
pub enum PlaylistAction {
    Play(usize),
    Remove(usize),
    Move { from: usize, to: usize },
    CycleRepeat,
    ToggleShuffle,
    Add,
    Save,
    Close,
    ShowInFileManager(usize),
    CopyPath(usize),
    /// A row was dragged out of the window: hand the file to the system drag-and-drop.
    DragOut(usize),
}

pub struct PlaylistModel<'a> {
    pub items: &'a [PathBuf],
    pub current: Option<usize>,
    pub repeat: Repeat,
    pub shuffle: bool,
}

const ROW_HEIGHT: f32 = 38.0;

/// Remembered between frames to bring the playing entry into view when the panel opens
/// or the playing entry changes (and only then, so the user's own scrolling stays).
#[derive(Clone, Copy)]
struct ScrollMemo {
    /// Last frame the panel was drawn (a gap = it was closed).
    frame: u64,
    current: Option<usize>,
    offset: f32,
}

/// New scroll offset showing row `row` (centred), or `None` when it is fully visible.
fn reveal_offset(row: usize, row_pitch: f32, offset: f32, view_h: f32) -> Option<f32> {
    let top = row as f32 * row_pitch;
    let bottom = top + ROW_HEIGHT;
    (top < offset || bottom > offset + view_h).then(|| (top - (view_h - ROW_HEIGHT) / 2.0).max(0.0))
}

pub fn panel_rect(window: Rect) -> Rect {
    let inset = size::CONTROLBAR_INSET;
    let width = (window.width() * 0.4).clamp(260.0, 360.0);
    let top = window.top() + size::TITLEBAR_HEIGHT + 4.0;
    let bottom = window.bottom() - inset - size::CONTROLBAR_HEIGHT - 10.0;
    Rect::from_min_max(pos2(window.right() - inset - width, top), pos2(window.right() - inset, bottom.max(top + 120.0)))
}

/// Toggle button whose icon is tinted with the accent colour when `on`.
pub fn toggle_icon(ui: &mut Ui, glyph: &str, tip: &str, on: bool) -> egui::Response {
    let resp = icon_button_ex(ui, "", tip, size::ICON_SIZE, None);
    let c = if on { color::ACCENT } else { color::TEXT_DIM };
    ui.painter().text(resp.rect.center(), Align2::CENTER_CENTER, glyph, icon_font(size::ICON_SIZE - 2.0), c);
    resp
}

pub fn playlist_panel(ui: &mut Ui, window: Rect, m: &PlaylistModel<'_>, alpha: f32) -> Vec<PlaylistAction> {
    let mut actions = Vec::new();
    if alpha <= 0.0 {
        return actions;
    }
    let rect = panel_rect(window);
    let memo_id = Id::new("pl_scroll_memo");
    let frame_nr = ui.ctx().cumulative_frame_nr();
    let memo = ui.data(|d| d.get_temp::<ScrollMemo>(memo_id));
    let opened = memo.is_none_or(|mm| mm.frame + 1 < frame_nr);
    let reveal = m.current.filter(|_| opened || memo.is_some_and(|mm| mm.current != m.current));
    let mut offset = memo.map_or(0.0, |mm| mm.offset);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)));
    child.multiply_opacity(alpha);
    let ui = &mut child;
    // Swallow clicks/drags on the panel background so they don't move the window.
    ui.interact(rect, Id::new("playlist_blocker"), Sense::click_and_drag());

    Frame::new()
        .fill(color::SURFACE)
        .stroke(Stroke::new(1.0, color::BORDER))
        .corner_radius(CornerRadius::same(size::PANEL_RADIUS))
        .shadow(panel_shadow())
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_min_size(rect.size() - vec2(16.0, 16.0));
            ui.set_max_size(rect.size() - vec2(16.0, 16.0));

            // Header.
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                // Five buttons leave little room in a narrow panel: drop the
                // counter first, then show it in place of the title.
                let w = ui.available_width();
                if w >= 290.0 {
                    ui.label(RichText::new(t!("playlist-title")).strong().size(15.0));
                }
                if !(290.0..330.0).contains(&w) {
                    let pos = m.current.map_or(0, |c| c + 1);
                    ui.label(RichText::new(format!("{pos}/{}", m.items.len())).color(color::TEXT_DIM).size(12.5));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if icon_button_ex(ui, icon::X, &t!("playlist-close"), size::ICON_SIZE - 2.0, None).clicked() {
                        actions.push(PlaylistAction::Close);
                    }
                    if icon_button(ui, icon::FLOPPY_DISK, &t!("playlist-save")).clicked() {
                        actions.push(PlaylistAction::Save);
                    }
                    if icon_button(ui, icon::PLUS, &t!("playlist-add")).clicked() {
                        actions.push(PlaylistAction::Add);
                    }
                    let rep_icon = if m.repeat == Repeat::One { icon::REPEAT_ONCE } else { icon::REPEAT };
                    let rep_tip = m.repeat.label();
                    if toggle_icon(ui, rep_icon, &rep_tip, m.repeat != Repeat::Off).clicked() {
                        actions.push(PlaylistAction::CycleRepeat);
                    }
                    let shuf_tip = t!(if m.shuffle { "shuffle-on" } else { "shuffle-off" });
                    if toggle_icon(ui, icon::SHUFFLE, &shuf_tip, m.shuffle).clicked() {
                        actions.push(PlaylistAction::ToggleShuffle);
                    }
                });
            });
            ui.add_space(4.0);
            let sep = ui.available_rect_before_wrap();
            ui.painter().hline(sep.x_range(), sep.top(), Stroke::new(1.0, color::BORDER));
            ui.add_space(6.0);

            if m.items.is_empty() {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(t!("playlist-empty-hint")).color(color::TEXT_DIM));
                });
                return;
            }

            let mut area = ScrollArea::vertical().auto_shrink([false, false]);
            if let Some(cur) = reveal {
                let pitch = ROW_HEIGHT + ui.spacing().item_spacing.y;
                if let Some(y) = reveal_offset(cur, pitch, offset, ui.available_height()) {
                    area = area.vertical_scroll_offset(y);
                }
            }
            let out = area.show_rows(ui, ROW_HEIGHT, m.items.len(), |ui, range| {
                for i in range {
                    row(ui, i, m, &mut actions);
                }
            });
            offset = out.state.offset.y;
        });
    ui.data_mut(|d| d.insert_temp(memo_id, ScrollMemo { frame: frame_nr, current: m.current, offset }));

    actions
}

fn row(ui: &mut Ui, i: usize, m: &PlaylistModel<'_>, actions: &mut Vec<PlaylistAction>) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click_and_drag());
    #[cfg(test)]
    tests::ROW_RECTS.with(|r| r.borrow_mut().push(rect));
    let is_current = m.current == Some(i);
    // Pointer position, not `resp.hovered()`: once the pointer is on the remove
    // button, that button (not the row) is the hovered widget, and the button
    // must still exist on the frame the click lands.
    let hovered = ui.rect_contains_pointer(rect) && !ui.ctx().dragged_id().is_some_and(|d| d != resp.id);
    let p = ui.painter();
    let radius = CornerRadius::same(size::BUTTON_RADIUS);

    if is_current {
        p.rect_filled(rect, radius, color::ACCENT.gamma_multiply(0.16));
    } else if hovered || resp.dragged() {
        p.rect_filled(rect, radius, color::SURFACE_HOVER);
    }

    // Leading: play glyph for the current entry, else the 1-based index.
    let lead = pos2(rect.left() + 18.0, rect.center().y);
    if is_current {
        p.text(lead, Align2::CENTER_CENTER, icon::PLAY, icon_font(14.0), color::ACCENT);
    } else {
        p.text(lead, Align2::CENTER_CENTER, (i + 1).to_string(), FontId::monospace(12.0), color::TEXT_DIM);
    }

    let name = m.items[i]
        .file_name()
        .map_or_else(|| m.items[i].to_string_lossy(), |n| n.to_string_lossy())
        .into_owned();
    let text_right = rect.right() - if hovered { 40.0 } else { 10.0 };
    let text_color = if is_current { color::TEXT } else { color::TEXT.gamma_multiply(0.85) };
    let galley = ui.painter().layout(name.clone(), FontId::proportional(14.0), text_color, f32::INFINITY);
    let text_rect = Rect::from_min_max(pos2(rect.left() + 36.0, rect.top()), pos2(text_right, rect.bottom()));
    let clipped = ui.painter().with_clip_rect(text_rect.intersect(ui.clip_rect()));
    clipped.galley(pos2(text_rect.left(), rect.center().y - galley.size().y / 2.0), galley.clone(), text_color);
    if galley.size().x > text_rect.width() {
        // Fade the overflow instead of hard-cutting it.
        let fade = Rect::from_min_max(pos2(text_rect.right() - 24.0, rect.top()), pos2(text_rect.right(), rect.bottom()));
        super::window::horizontal_gradient(&clipped, fade, Color32::TRANSPARENT, color::SURFACE);
    }

    // Remove button on hover.
    let mut removed = false;
    if hovered {
        let btn = Rect::from_center_size(pos2(rect.right() - 20.0, rect.center().y), vec2(28.0, 28.0));
        let b = ui.interact(btn, Id::new(("pl_remove", i)), Sense::click());
        if b.hovered() {
            ui.painter().rect_filled(btn, CornerRadius::same(7), color::SURFACE_ACTIVE);
        }
        ui.painter().text(btn.center(), Align2::CENTER_CENTER, icon::X, icon_font(14.0), color::TEXT_DIM);
        if b.clicked() {
            actions.push(PlaylistAction::Remove(i));
            removed = true;
        }
    }

    let resp = resp.on_hover_text(&name);
    if !removed && resp.double_clicked() {
        actions.push(PlaylistAction::Play(i));
    }

    match super::context_menu::file_menu(&resp) {
        Some(FileAction::ShowInFileManager) => actions.push(PlaylistAction::ShowInFileManager(i)),
        Some(FileAction::CopyPath) => actions.push(PlaylistAction::CopyPath(i)),
        None => {}
    }

    // Dragged past the window edge: export the file (once per drag).
    let tried = Id::new(("pl_drag_out", resp.id));
    if resp.drag_started() {
        ui.data_mut(|d| d.remove::<bool>(tried));
    }
    if resp.dragged()
        && let Some(pos) = ui.ctx().pointer_latest_pos()
        && !ui.ctx().content_rect().contains(pos)
        && !ui.data(|d| d.get_temp::<bool>(tried).unwrap_or(false))
    {
        ui.data_mut(|d| d.insert_temp(tried, true));
        actions.push(PlaylistAction::DragOut(i));
    }

    // Drag to reorder.
    resp.dnd_set_drag_payload(i);
    if let Some(from) = resp.dnd_hover_payload::<usize>()
        && *from != i
    {
        let y = if *from < i { rect.bottom() } else { rect.top() };
        ui.painter().hline(rect.x_range(), y, Stroke::new(2.0, color::ACCENT));
    }
    if let Some(from) = resp.dnd_release_payload::<usize>()
        && *from != i
    {
        actions.push(PlaylistAction::Move { from: *from, to: i });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        pub static ROW_RECTS: RefCell<Vec<Rect>> = const { RefCell::new(Vec::new()) };
    }

    /// Drives the panel with synthetic pointer input: hovering a row and
    /// clicking its × must yield `Remove`.
    #[test]
    fn remove_button_click() {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        ctx.set_fonts(fonts);
        let items: Vec<PathBuf> = ["a.mp4", "b.mp4", "c.mp4"].iter().map(PathBuf::from).collect();
        let model = PlaylistModel { items: &items, current: Some(2), repeat: Repeat::Off, shuffle: false };
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0));

        let frame = |events: Vec<egui::Event>| -> Vec<PlaylistAction> {
            ROW_RECTS.with(|r| r.borrow_mut().clear());
            let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let mut actions = Vec::new();
            let mut out = ctx.run_ui(input, |ui| {
                actions = playlist_panel(ui, screen, &model, 1.0);
            });
            out.textures_delta.clear(); // no renderer in tests
            actions
        };

        frame(vec![]);
        frame(vec![]);
        let row = ROW_RECTS.with(|r| r.borrow()[1]);
        let x = egui::pos2(row.right() - 20.0, row.center().y);
        let press = |pressed| egui::Event::PointerButton {
            pos: x,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut all = Vec::new();
        all.extend(frame(vec![egui::Event::PointerMoved(x)]));
        all.extend(frame(vec![]));
        all.extend(frame(vec![press(true)]));
        all.extend(frame(vec![press(false)]));
        all.extend(frame(vec![]));
        assert!(
            all.iter().any(|a| matches!(a, PlaylistAction::Remove(1))),
            "clicking × on row 2 should remove it"
        );
        assert!(!all.iter().any(|a| matches!(a, PlaylistAction::Play(_))), "single click must not play");
    }

    struct Harness {
        ctx: egui::Context,
        items: Vec<PathBuf>,
        screen: Rect,
    }

    impl Harness {
        fn new() -> Self {
            let ctx = egui::Context::default();
            let mut fonts = egui::FontDefinitions::default();
            egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
            ctx.set_fonts(fonts);
            let items = ["a.mp4", "b.mp4", "c.mp4"].iter().map(PathBuf::from).collect();
            Self { ctx, items, screen: Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0)) }
        }

        fn frame(&self, events: Vec<egui::Event>) -> Vec<PlaylistAction> {
            ROW_RECTS.with(|r| r.borrow_mut().clear());
            let model = PlaylistModel { items: &self.items, current: Some(2), repeat: Repeat::Off, shuffle: false };
            let input = egui::RawInput { screen_rect: Some(self.screen), events, ..Default::default() };
            let mut actions = Vec::new();
            let mut out = self.ctx.run_ui(input, |ui| {
                actions = playlist_panel(ui, self.screen, &model, 1.0);
            });
            out.textures_delta.clear();
            actions
        }
    }

    fn button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() }
    }

    /// Right-click on a row opens the file menu; its first item = show in file manager.
    #[test]
    fn row_context_menu() {
        let h = Harness::new();
        h.frame(vec![]);
        h.frame(vec![]);
        let row = ROW_RECTS.with(|r| r.borrow()[0]);
        let at = egui::pos2(row.left() + 60.0, row.center().y);
        let secondary = egui::PointerButton::Secondary;
        let mut all = Vec::new();
        all.extend(h.frame(vec![egui::Event::PointerMoved(at)]));
        all.extend(h.frame(vec![button(at, secondary, true)]));
        all.extend(h.frame(vec![button(at, secondary, false)]));
        all.extend(h.frame(vec![]));
        assert!(egui::Popup::is_any_open(&h.ctx), "right-click should open the menu");
        // The menu opens at the pointer; its first row is just below/right of it.
        let item = at + vec2(40.0, 14.0);
        let primary = egui::PointerButton::Primary;
        all.extend(h.frame(vec![egui::Event::PointerMoved(item)]));
        all.extend(h.frame(vec![button(item, primary, true)]));
        all.extend(h.frame(vec![button(item, primary, false)]));
        all.extend(h.frame(vec![]));
        assert!(
            all.iter().any(|a| matches!(a, PlaylistAction::ShowInFileManager(0))),
            "menu item should act on row 1, got {:?}",
            all.iter().map(|a| format!("{a:?}")).collect::<Vec<_>>()
        );
    }

    /// Dragging a row past the window edge asks for a system drag, once.
    #[test]
    fn drag_out_of_window() {
        let h = Harness::new();
        h.frame(vec![]);
        h.frame(vec![]);
        let row = ROW_RECTS.with(|r| r.borrow()[1]);
        let start = egui::pos2(row.left() + 60.0, row.center().y);
        let primary = egui::PointerButton::Primary;
        let mut all = Vec::new();
        all.extend(h.frame(vec![egui::Event::PointerMoved(start)]));
        all.extend(h.frame(vec![button(start, primary, true)]));
        // Inside the window: plain reorder drag.
        for dx in [10.0, 30.0, 60.0] {
            all.extend(h.frame(vec![egui::Event::PointerMoved(start + vec2(dx, 0.0))]));
        }
        assert!(!all.iter().any(|a| matches!(a, PlaylistAction::DragOut(_))), "no drag out inside the window");
        // Past the right edge (Wayland keeps sending motion during the implicit grab).
        for x in [1290.0, 1300.0, 1320.0] {
            all.extend(h.frame(vec![egui::Event::PointerMoved(egui::pos2(x, start.y))]));
        }
        let outs = all.iter().filter(|a| matches!(a, PlaylistAction::DragOut(1))).count();
        assert_eq!(outs, 1, "one drag-out request for row 2");
    }

    #[test]
    fn reveal_offset_only_when_hidden() {
        let pitch = ROW_HEIGHT + 4.0;
        // Row 2 is inside a 400 px view at offset 0: leave it.
        assert_eq!(reveal_offset(2, pitch, 0.0, 400.0), None);
        // Row 50 is below: centre it.
        let y = reveal_offset(50, pitch, 0.0, 400.0).unwrap();
        let top = 50.0 * pitch;
        assert!(y < top && top + ROW_HEIGHT < y + 400.0, "row 50 visible after scrolling to {y}");
        assert!(((top - y) - (400.0 - ROW_HEIGHT) / 2.0).abs() < 0.01, "centred");
        // Row 0 while scrolled down: back to the top, not negative.
        assert_eq!(reveal_offset(0, pitch, 500.0, 400.0), Some(0.0));
        // Partly cut off at the bottom counts as hidden.
        assert!(reveal_offset(9, pitch, 0.0, 9.0 * pitch + 10.0).is_some());
    }

    /// The playing entry far down (after it changed) is scrolled into view.
    #[test]
    fn opens_scrolled_to_current() {
        let mut h = Harness::new();
        h.items = (0..200).map(|i| PathBuf::from(format!("{i}.mp4"))).collect();
        let memo = |h: &Harness| h.ctx.data(|d| d.get_temp::<ScrollMemo>(Id::new("pl_scroll_memo"))).unwrap();
        for _ in 0..3 {
            h.frame(vec![]);
        }
        // The harness plays row 3, visible at the top: no scrolling.
        assert_eq!(memo(&h).offset, 0.0);

        // The playing entry changes to one far down (next/previous, auto-advance …).
        let model = PlaylistModel { items: &h.items, current: Some(150), repeat: Repeat::Off, shuffle: false };
        let input = || egui::RawInput { screen_rect: Some(h.screen), ..Default::default() };
        for _ in 0..3 {
            let mut out = h.ctx.run_ui(input(), |ui| {
                playlist_panel(ui, h.screen, &model, 1.0);
            });
            out.textures_delta.clear();
        }
        let pitch = ROW_HEIGHT + h.ctx.global_style().spacing.item_spacing.y;
        let top = 150.0 * pitch - memo(&h).offset;
        assert!(top >= 0.0 && top + ROW_HEIGHT <= panel_rect(h.screen).height(), "row 151 shown (at {top})");
    }
}