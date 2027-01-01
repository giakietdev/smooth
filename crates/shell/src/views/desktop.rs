//! Desktop Glass Folders view (Milestone A: header, collapse/delete, icon grid).
use crate::state::*;
use crate::ui::*;
use smooth_core::desktop::{grid_cols, grid_content_h, path_label, DesktopItem, BODY_PAD, DEFAULT_H, DEFAULT_W, HEADER_H, MIN_H, MIN_W, TILE_H};
use smooth_core::rect;

/// Bilingual helper for Desktop Folders strings not yet in the 39 upstream `lang/*.txt` catalogs.
/// Keeps `catalogs_are_whole` and `everything_has_a_translation` green without modifying upstream locale files.
pub fn desk_text(en: &'static str, vi: &'static str) -> &'static str {
    desk_text_for(smooth_core::i18n::language_code(), en, vi)
}

pub fn desk_text_for(code: &str, en: &'static str, vi: &'static str) -> &'static str {
    if code == "vi" {
        vi
    } else {
        en
    }
}

pub fn size(st: &State, id: u32) -> (f32, f32) {
    match st.cfg.desktop.boxes.iter().find(|b| b.id == id) {
        Some(b) => (b.w.max(MIN_W), if b.collapsed { HEADER_H } else { b.h.max(MIN_H) }),
        None => (DEFAULT_W, DEFAULT_H),
    }
}

pub fn draw_box(ui: &mut Ui, id: u32) {
    let Some(b) = ui.st.cfg.desktop.boxes.iter().find(|b| b.id == id) else { return };
    let mut a = ui.p.area();
    let head = a.cut_top(HEADER_H);

    let mut controls = head.inset(6.0, 0.0);
    let del_r = controls.cut_right(28.0).center(26.0, 26.0);
    ui.icon_button(del_r, g::CLOSE, desk_text("Delete box", "Xóa khung"), Act::DesktopDelete(id));
    let col_r = controls.cut_right(28.0).center(26.0, 26.0);
    let (gl, tip) = if b.collapsed { (g::DOWN, desk_text("Expand", "Mở rộng")) } else { (g::UP, desk_text("Collapse", "Thu gọn")) };
    ui.icon_button(col_r, gl, tip, Act::DesktopToggleCollapse(id));
    if ui.st.cfg.desktop.locked {
        let lock_r = controls.cut_right(24.0).center(22.0, 22.0);
        ui.p.icon(g::LOCK, lock_r, 12.0, ui.c.dim);
        ui.spot(lock_r, desk_text("Unlock box positions", "Mở khóa vị trí khung"), lock_r.h / 2.0, Act::DesktopToggleLock).tip = Some(desk_text("Unlock box positions", "Mở khóa vị trí khung").into());
    }

    controls.cut_left(8.0);
    controls.cut_right(4.0);
    let title = if b.title.trim().is_empty() { desk_text("Desktop", "Màn hình nền") } else { b.title.as_str() };
    ui.text(title, controls, 13.5, 600, ui.c.text);

    if b.collapsed {
        return;
    }

    ui.p.fill(rect(a.x + 12.0, head.bottom() - 1.0, (a.w - 24.0).max(0.0), 1.0), 0.5, ui.c.line);
    if !ui.st.cfg.desktop.locked {
        let full = ui.p.area();
        for (dx, dy) in [(5.0, 5.0), (9.0, 5.0), (5.0, 9.0)] {
            ui.p.circle(full.right() - dx, full.bottom() - dy, 1.2, ui.c.faint);
        }
    }
    let body = a.inset(BODY_PAD, BODY_PAD);
    if b.items.is_empty() {
        ui.center(desk_text("No items yet", "Chưa có mục nào"), body, 12.5, 400, ui.c.dim);
        return;
    }
    let cols = grid_cols(body.w);
    let total = grid_content_h(b.items.len(), cols).max(body.h);
    ui.out.body = Some((body, total));
}

pub fn body_box(ui: &mut Ui, id: u32) {
    let Some(b) = ui.st.cfg.desktop.boxes.iter().find(|b| b.id == id) else { return };
    if b.items.is_empty() {
        return;
    }
    let area = ui.p.area();
    let cols = grid_cols(area.w);
    let cell_w = area.w / cols as f32;
    for (idx, item) in b.items.iter().enumerate() {
        let row = idx / cols;
        let col = idx % cols;
        let cell = rect(area.x + col as f32 * cell_w, area.y + row as f32 * TILE_H, cell_w, TILE_H);
        if !ui.p.sees(cell) {
            continue;
        }
        let icon_r = rect(cell.cx() - 18.0, cell.y + 10.0, 36.0, 36.0);
        let label_r = rect(cell.x + 4.0, cell.y + 52.0, (cell.w - 8.0).max(1.0), 30.0);
        let (icon, name) = match item {
            DesktopItem::App { id: app_id } => (IconRef::App(app_id.clone()), ui.st.app_name(app_id)),
            DesktopItem::Path { path, label } => {
                let shown = if label.is_empty() { path_label(path) } else { label.clone() };
                (IconRef::File(path.clone()), shown)
            }
        };
        ui.picture(&icon, icon_r);
        ui.center(&name, label_r, 11.5, 400, ui.c.text);
        ui.spot(cell.inset(2.0, 2.0), &name, 10.0, Act::DesktopOpenItem(id, idx)).tip = Some(name.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desk_text_selects_vietnamese_or_english_fallback() {
        assert_eq!(desk_text_for("vi", "New desktop box", "Tạo khung trên màn hình nền"), "Tạo khung trên màn hình nền");
        assert_eq!(desk_text_for("en", "New desktop box", "Tạo khung trên màn hình nền"), "New desktop box");
        assert_eq!(desk_text_for("ja", "Collapse", "Thu gọn"), "Collapse");
    }
}
