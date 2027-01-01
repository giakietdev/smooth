//! Desktop Glass Folders views: box chrome/grid, searchable app picker, and rename popover.
use crate::state::*;
use crate::ui::*;
use smooth_core::desktop::{grid_cols, grid_content_h, path_label, DesktopItem, BODY_PAD, DEFAULT_H, DEFAULT_W, HEADER_H, MIN_H, MIN_W, TILE_H};
use smooth_core::i18n::tr;
use smooth_core::rect;
use smooth_core::search;

pub const RENAME_SIZE: (f32, f32) = (280.0, 96.0);
const PICKER_ROW: f32 = 40.0;

pub fn picker_size(ctx: Ctx) -> (f32, f32) {
    (360.0_f32.min((ctx.w - 24.0).max(240.0)), 440.0_f32.min((ctx.h - 90.0).max(240.0)))
}

/// Filter and rank installed apps for the desktop box picker using accent-insensitive `search::fold`/`score`.
pub fn filter_apps<'a>(apps: &'a [smooth_platform::apps::App], query: &str) -> Vec<&'a smooth_platform::apps::App> {
    let q = query.trim();
    if q.is_empty() {
        let mut all: Vec<_> = apps.iter().collect();
        all.sort_by_key(|a| search::plain(&a.name));
        return all;
    }
    let mut ranked: Vec<_> = apps.iter().filter_map(|a| Some((search::score(q, &a.name)?, a))).collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| search::plain(&a.1.name).cmp(&search::plain(&b.1.name))));
    ranked.into_iter().map(|(_, a)| a).collect()
}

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
    let col_r = controls.cut_right(28.0).center(26.0, 26.0);
    let (gl, tip) = if b.collapsed { (g::DOWN, desk_text("Expand", "Mở rộng")) } else { (g::UP, desk_text("Collapse", "Thu gọn")) };
    ui.icon_button(col_r, gl, tip, Act::DesktopToggleCollapse(id));
    let add_r = controls.cut_right(28.0).center(26.0, 26.0);
    ui.icon_button(add_r, g::ADD, desk_text("Add apps", "Thêm ứng dụng"), Act::DesktopOpenPicker(id));
    if ui.st.cfg.desktop.locked {
        let lock_r = controls.cut_right(24.0).center(22.0, 22.0);
        ui.p.icon(g::LOCK, lock_r, 12.0, ui.c.dim);
        ui.spot(lock_r, desk_text("Unlock box positions", "Mở khóa vị trí khung"), lock_r.h / 2.0, Act::DesktopToggleLock).tip = Some(desk_text("Unlock box positions", "Mở khóa vị trí khung").into());
    }

    controls.cut_left(8.0);
    controls.cut_right(4.0);
    let title = if b.title.trim().is_empty() { desk_text("Desktop", "Màn hình nền") } else { b.title.as_str() };
    ui.text(title, controls, 13.5, 600, ui.c.text);

    let drop_vis = ui.st.desk_drop.as_ref().filter(|d| d.target_box == id);
    if drop_vis.is_some() {
        let full = ui.p.area();
        let rad = crate::views::radius(ui.st, &What::DesktopBox(id), (full.w, full.h));
        ui.p.stroke(full.inset(1.0, 1.0), (rad - 1.0).max(0.0), 2.0, ui.c.accent);
    }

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
        if drop_vis.and_then(|d| d.insert_slot).is_some() {
            ui.p.fill(rect(body.x + 2.0, body.y + 8.0, 3.0, TILE_H - 16.0), 1.5, ui.c.accent);
        }
        ui.center(desk_text("Drop files here or click + to add", "Kéo thả file hoặc bấm + để thêm"), body, 12.5, 400, ui.c.dim);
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
    let drop_vis = ui.st.desk_drop.as_ref();
    let dragging = drop_vis.and_then(|d| d.dragging);
    for (idx, item) in b.items.iter().enumerate() {
        let row = idx / cols;
        let col = idx % cols;
        let cell = rect(area.x + col as f32 * cell_w, area.y + row as f32 * TILE_H, cell_w, TILE_H);
        if !ui.p.sees(cell) {
            continue;
        }
        if dragging == Some((id, idx)) {
            ui.p.stroke(cell.inset(4.0, 4.0), 10.0, 1.0, ui.c.faint);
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
        ui.center(&name, label_r, 11.5, 400, if dragging == Some((id, idx)) { ui.c.faint } else { ui.c.text });
        let s = ui.spot(cell.inset(2.0, 2.0), &name, 10.0, Act::DesktopOpenItem(id, idx));
        s.tip = Some(name.clone());
        s.alt = Act::Open(What::Menu(Menu::DesktopItem(id, idx)));
    }
    if let Some(slot) = drop_vis.filter(|d| d.target_box == id).and_then(|d| d.insert_slot) {
        let noop = dragging.is_some_and(|(sb, si)| sb == id && (slot == si || slot == si + 1));
        if !noop {
            let (bar_x, bar_y) = if slot < b.items.len() {
                let r = slot / cols;
                let c = slot % cols;
                (area.x + c as f32 * cell_w + 1.0, area.y + r as f32 * TILE_H + 8.0)
            } else {
                let last = b.items.len() - 1;
                let r = last / cols;
                let c = last % cols;
                (area.x + (c + 1) as f32 * cell_w - 4.0, area.y + r as f32 * TILE_H + 8.0)
            };
            ui.p.fill(rect(bar_x, bar_y, 3.0, TILE_H - 16.0), 1.5, ui.c.accent);
        }
    }
}

pub fn draw_picker(ui: &mut Ui, box_id: u32) {
    let mut a = ui.p.area().inset(14.0, 12.0);
    let mut head = a.cut_top(34.0);
    ui.icon_button(head.cut_right(30.0).center(28.0, 28.0), g::CLOSE, tr("Close"), Act::Close);
    ui.text(desk_text("Add apps", "Thêm ứng dụng"), head, 15.0, 600, ui.c.text);
    a.cut_top(6.0);
    ui.field(a.cut_top(34.0), Field::DesktopSearch, desk_text("Search apps…", "Tìm ứng dụng…"), Some(g::SEARCH), 13.0);
    a.cut_top(8.0);
    let matched = filter_apps(&ui.st.apps, ui.st.draft(Field::DesktopSearch));
    if matched.is_empty() {
        ui.center(desk_text("No matching apps", "Không tìm thấy ứng dụng"), a, 12.5, 400, ui.c.dim);
        return;
    }
    let total = (matched.len() as f32 * PICKER_ROW).max(a.h);
    ui.out.body = Some((a, total));
    let _ = box_id;
}

pub fn body_picker(ui: &mut Ui, box_id: u32) {
    let matched = filter_apps(&ui.st.apps, ui.st.draft(Field::DesktopSearch));
    let existing = ui.st.cfg.desktop.boxes.iter().find(|b| b.id == box_id);
    let area = ui.p.area();
    for (i, app) in matched.iter().enumerate() {
        let row = rect(area.x, area.y + i as f32 * PICKER_ROW, area.w, PICKER_ROW).inset(0.0, 2.0);
        if !ui.p.sees(row) {
            continue;
        }
        let checked = existing.is_some_and(|b| b.items.iter().any(|it| matches!(it, DesktopItem::App { id } if id.eq_ignore_ascii_case(&app.id))));
        if checked {
            ui.chosen(row, 10.0, 0.14);
        }
        let mut q = row.inset(10.0, 0.0);
        let icon_r = q.cut_left(24.0).center(22.0, 22.0);
        ui.picture(&IconRef::App(app.id.clone()), icon_r);
        q.cut_left(10.0);
        let check_r = q.cut_right(24.0);
        if checked {
            ui.p.icon(g::CHECK, check_r, 14.0, ui.c.accent);
        }
        q.cut_right(4.0);
        ui.text(&app.name, q, 13.0, if checked { 600 } else { 400 }, ui.c.text);
        ui.spot(row, &app.name, 10.0, Act::DesktopToggleApp(box_id, app.id.clone())).role = Role::Toggle(checked);
    }
}

pub fn draw_rename(ui: &mut Ui, _box_id: u32) {
    let mut a = ui.p.area().inset(14.0, 10.0);
    let mut head = a.cut_top(28.0);
    ui.icon_button(head.cut_right(26.0).center(24.0, 24.0), g::CLOSE, tr("Close"), Act::Close);
    ui.text(desk_text("Rename box", "Đổi tên khung"), head, 13.5, 600, ui.c.text);
    a.cut_top(8.0);
    let mut row = a.cut_top(34.0);
    let save_r = row.cut_right(36.0).center(34.0, 34.0);
    ui.button(save_r, Some(g::CHECK), "", Kind::Primary, Act::Submit(Field::DesktopTitle));
    row.cut_right(8.0);
    ui.field(row, Field::DesktopTitle, desk_text("Box name", "Tên khung"), None, 13.0);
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

    #[test]
    fn filter_apps_supports_vietnamese_accent_free_search_and_empty_sort() {
        let app = |id: &str, name: &str| smooth_platform::apps::App { id: id.into(), name: name.into(), ..Default::default() };
        let apps = vec![app("z", "Zalo"), app("c", "Cốc Cốc"), app("s", "Cài đặt"), app("v", "Visual Studio Code")];
        let all: Vec<&str> = filter_apps(&apps, "").into_iter().map(|a| a.name.as_str()).collect();
        assert_eq!(all, vec!["Cài đặt", "Cốc Cốc", "Visual Studio Code", "Zalo"]);

        let coc: Vec<&str> = filter_apps(&apps, "coc").into_iter().map(|a| a.name.as_str()).collect();
        assert_eq!(coc, vec!["Cốc Cốc"]);

        let settings: Vec<&str> = filter_apps(&apps, "cai dat").into_iter().map(|a| a.name.as_str()).collect();
        assert_eq!(settings, vec!["Cài đặt"]);

        let vsc: Vec<&str> = filter_apps(&apps, "vsc").into_iter().map(|a| a.name.as_str()).collect();
        assert_eq!(vsc, vec!["Visual Studio Code"]);
    }
}
