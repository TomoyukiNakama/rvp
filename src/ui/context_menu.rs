//! Right-click menus: over the video area and on playlist rows.

use egui::{Align2, CornerRadius, FontId, Popup, Response, Sense, vec2};
use egui_phosphor::regular as icon;

use crate::theme::color;
use crate::ui::widgets::icon_font;

/// Actions of the menu over the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextAction {
    ResizeToVideo,
    ShowInFileManager,
    CopyPath,
}

/// Actions of the menu on a file (playlist row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAction {
    ShowInFileManager,
    CopyPath,
}

/// Which items of the video menu are enabled.
#[derive(Debug, Clone, Copy)]
pub struct MenuState {
    /// A file is loaded.
    pub has_file: bool,
    /// A video frame is shown (not an audio-only file).
    pub has_video: bool,
}

pub struct Item<A> {
    pub icon: &'static str,
    pub label: String,
    pub action: A,
    pub enabled: bool,
}

const ROW_HEIGHT: f32 = 28.0;
const ICON_COLUMN: f32 = 30.0;
const PAD_RIGHT: f32 = 14.0;

/// Menu over the video, shown when `resp` is right-clicked.
pub fn context_menu(resp: &Response, state: MenuState) -> Option<ContextAction> {
    menu(
        resp,
        vec![
            Item {
                icon: icon::ARROWS_OUT_SIMPLE,
                label: t!("menu-resize-to-video"),
                action: ContextAction::ResizeToVideo,
                enabled: state.has_video,
            },
            Item {
                icon: icon::FOLDER_OPEN,
                label: t!("menu-show-in-file-manager"),
                action: ContextAction::ShowInFileManager,
                enabled: state.has_file,
            },
            Item { icon: icon::COPY, label: t!("menu-copy-path"), action: ContextAction::CopyPath, enabled: state.has_file },
        ],
    )
}

/// Menu on a file (playlist row), shown when `resp` is right-clicked.
pub fn file_menu(resp: &Response) -> Option<FileAction> {
    menu(
        resp,
        vec![
            Item {
                icon: icon::FOLDER_OPEN,
                label: t!("menu-show-in-file-manager"),
                action: FileAction::ShowInFileManager,
                enabled: true,
            },
            Item { icon: icon::COPY, label: t!("menu-copy-path"), action: FileAction::CopyPath, enabled: true },
        ],
    )
}

/// A right-click menu with `items`; returns the chosen action.
pub fn menu<A: Copy>(resp: &Response, items: Vec<Item<A>>) -> Option<A> {
    let font = FontId::proportional(13.5);
    // Popup rows need a fixed width (available_width() inside a popup is the parent's).
    let text_w = items
        .iter()
        .map(|it| resp.ctx.fonts_mut(|f| f.layout_no_wrap(it.label.clone(), font.clone(), color::TEXT).size().x))
        .fold(0.0, f32::max);
    let width = (ICON_COLUMN + text_w + PAD_RIGHT).ceil();

    let mut chosen = None;
    Popup::context_menu(resp).width(width).show(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 1.0;
        for it in items {
            let sense = if it.enabled { Sense::click() } else { Sense::hover() };
            let (r, item) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), sense);
            if it.enabled && item.hovered() {
                ui.painter().rect_filled(r, CornerRadius::same(7), color::SURFACE_HOVER);
            }
            let c = if it.enabled { color::TEXT } else { color::TEXT_DIM.gamma_multiply(0.6) };
            let p = ui.painter();
            p.text(r.left_center() + vec2(ICON_COLUMN / 2.0, 0.0), Align2::CENTER_CENTER, it.icon, icon_font(16.0), c);
            p.text(r.left_center() + vec2(ICON_COLUMN, 0.0), Align2::LEFT_CENTER, it.label, font.clone(), c);
            if item.clicked() {
                chosen = Some(it.action);
                ui.close();
            }
        }
    });
    chosen
}
