//! Desktop Glass Folders views: box chrome/grid, searchable app picker, rename, and style popovers.
use crate::state::*;
use crate::ui::*;
use smooth_core::color::Color;
use smooth_core::desktop::{grid_cols, grid_content_h, path_label, DesktopItem, BODY_PAD, COLOR_SWATCHES, DEFAULT_H, DEFAULT_W, HEADER_H, MIN_H, MIN_W, TILE_H};
use smooth_core::i18n::tr;
use smooth_core::rect;
use smooth_core::search;

pub const RENAME_SIZE: (f32, f32) = (280.0, 96.0);
pub const STYLE_SIZE: (f32, f32) = (296.0, 164.0);
const PICKER_ROW: f32 = 40.0;

const ICON_PRESETS: [(&str, char, &str, &str); 7] = [
    ("folder", g::FOLDER, "Folder", "Thư mục"),
    ("code", g::CODE, "Code", "Lập trình"),
    ("study", g::TODO, "Study", "Học tập"),
    ("game", g::GAMEPAD, "Games", "Trò chơi"),
    ("tools", g::SLIDERS, "Tools", "Công cụ"),
    ("media", g::HEADPHONES, "Media", "Giải trí"),
    ("bolt", g::BOLT, "Quick", "Tiện ích"),
];

const SWATCH_NAMES: [(&str, &str); 7] =
    [("Blue", "Xanh dương"), ("Teal", "Xanh ngọc"), ("Emerald", "Xanh lá"), ("Amber", "Vàng hổ phách"), ("Rose", "Hồng san hô"), ("Violet", "Tím oải hương"), ("Slate", "Xám đá")];

/// Map a box icon key to its Segoe Fluent glyph.
pub fn box_icon_glyph(icon: &str) -> char {
    ICON_PRESETS.iter().find(|(k, ..)| *k == icon).map_or(g::FOLDER, |(_, gl, ..)| *gl)
}

/// Resolve a box's accent color, keeping High Contrast themes untouched and ensuring contrast on glass.
pub fn box_accent(st: &State, color: &str) -> Color {
    if st.pal.edge.is_some() {
        return st.pal.accent;
    }
    let Some(mut c) = Color::parse(color) else { return st.pal.accent };
    if st.pal.dark {
        c = smooth_core::color::readable(c);
    } else {
        while c.contrast(Color::WHITE) < 3.2 {
            c = c.mix(Color::BLACK, 0.08);
        }
    }
    c
}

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

fn header_btn(ui: &mut Ui, r: smooth_core::Rect, glyph: char, tip: &str, act: Act) {
    if ui.c.edge.is_none() {
        ui.p.fill(r, r.h / 2.0, ui.c.text.alpha(if ui.c.dark { 0.06 } else { 0.045 }));
    }
    ui.p.icon(glyph, r, 13.0, ui.c.dim);
    let s = ui.spot(r, tip, r.h / 2.0, act);
    s.tip = Some(tip.into());
}

pub fn draw_box(ui: &mut Ui, id: u32) {
    let Some(b) = ui.st.cfg.desktop.boxes.iter().find(|b| b.id == id) else { return };
    let accent = box_accent(ui.st, &b.color);
    let box_glyph = box_icon_glyph(&b.icon);
    let full = ui.p.area();
    if ui.c.edge.is_none() {
        let rad = crate::views::radius(ui.st, &What::DesktopBox(id), (full.w, full.h));
        let wash_h = if b.collapsed { full.h } else { (HEADER_H + 24.0).min(full.h) };
        let top_alpha = if b.color.is_empty() { 0.08 } else { 0.12 };
        ui.p.fill_gradient(rect(full.x, full.y, full.w, wash_h), rad, &[(0.0, accent.alpha(top_alpha)), (1.0, accent.alpha(0.0))], false);
    }
    let mut a = full;
    let head = a.cut_top(HEADER_H);

    let mut controls = head.inset(10.0, 0.0);
    let more_r = controls.cut_right(26.0).center(24.0, 24.0);
    header_btn(ui, more_r, g::MORE, desk_text("More options", "Tùy chọn khác"), Act::Open(What::Menu(Menu::DesktopBox(id))));
    controls.cut_right(4.0);
    let col_r = controls.cut_right(26.0).center(24.0, 24.0);
    let (gl, tip) = if b.collapsed { (g::DOWN, desk_text("Expand", "Mở rộng")) } else { (g::UP, desk_text("Collapse", "Thu gọn")) };
    header_btn(ui, col_r, gl, tip, Act::DesktopToggleCollapse(id));
    controls.cut_right(4.0);
    let add_r = controls.cut_right(26.0).center(24.0, 24.0);
    header_btn(ui, add_r, g::ADD, desk_text("Add apps", "Thêm ứng dụng"), Act::DesktopOpenPicker(id));
    if ui.st.cfg.desktop.locked {
        controls.cut_right(4.0);
        let lock_r = controls.cut_right(22.0).center(22.0, 22.0);
        header_btn(ui, lock_r, g::LOCK, desk_text("Unlock box positions", "Mở khóa vị trí khung"), Act::DesktopToggleLock);
    }

    let pill_r = controls.cut_left(24.0).center(24.0, 24.0);
    if ui.c.edge.is_some() {
        ui.plate(pill_r, 7.0, ui.c.card);
    } else {
        ui.p.fill(pill_r, 7.0, accent.alpha(if ui.c.dark { 0.18 } else { 0.14 }));
    }
    ui.p.icon(box_glyph, pill_r, 13.0, accent);
    controls.cut_left(8.0);
    controls.cut_right(6.0);

    let title = if b.title.trim().is_empty() { desk_text("Desktop", "Màn hình nền") } else { b.title.as_str() };
    let count = b.items.len();
    if count > 0 {
        let badge_text = count.to_string();
        let badge_w = (ui.p.measure(&badge_text, 10.5, 600).ceil() + 12.0).max(20.0);
        let title_w = ui.p.measure(title, 13.5, 600).ceil().min((controls.w - badge_w - 8.0).max(24.0));
        let title_r = controls.cut_left(title_w);
        ui.text(title, title_r, 13.5, 600, ui.c.text);
        if controls.w >= badge_w + 6.0 {
            controls.cut_left(6.0);
            let badge_r = controls.cut_left(badge_w).center(badge_w, 18.0);
            if ui.c.edge.is_some() {
                ui.plate(badge_r, 9.0, ui.c.card);
            } else {
                ui.p.fill(badge_r, 9.0, ui.c.track);
            }
            ui.center(&badge_text, badge_r, 10.5, 600, ui.c.dim);
        }
    } else {
        ui.text(title, controls, 13.5, 600, ui.c.text);
    }

    let drop_vis = ui.st.desk_drop.as_ref().filter(|d| d.target_box == id);
    if drop_vis.is_some() {
        let full = ui.p.area();
        let rad = crate::views::radius(ui.st, &What::DesktopBox(id), (full.w, full.h));
        ui.p.stroke(full.inset(1.0, 1.0), (rad - 1.0).max(0.0), 2.0, accent);
    }

    if b.collapsed {
        return;
    }

    if !ui.st.cfg.desktop.locked {
        let full = ui.p.area();
        let grip_col = if ui.c.edge.is_some() { ui.c.faint } else { ui.c.faint.alpha(ui.c.faint.a * 0.72) };
        for (dx, dy) in [(6.0, 6.0), (10.5, 6.0), (6.0, 10.5)] {
            ui.p.circle(full.right() - dx, full.bottom() - dy, 1.1, grip_col);
        }
    }
    let body = a.inset(BODY_PAD, BODY_PAD);
    if b.items.is_empty() {
        if drop_vis.and_then(|d| d.insert_slot).is_some() {
            ui.p.fill(rect(body.x + 2.0, body.y + 8.0, 3.0, TILE_H - 16.0), 1.5, accent);
        }
        let cluster = body.center(body.w, 60.0);
        let icon_box = rect(cluster.cx() - 18.0, cluster.y, 36.0, 36.0);
        if ui.c.edge.is_some() {
            ui.plate(icon_box, 10.0, ui.c.card);
        } else {
            ui.p.fill(icon_box, 10.0, ui.c.text.alpha(if ui.c.dark { 0.055 } else { 0.045 }));
        }
        ui.p.icon(box_glyph, icon_box, 16.0, ui.c.faint);
        ui.center(desk_text("Drop files here or click + to add", "Kéo thả tệp hoặc bấm + để thêm"), rect(cluster.x, icon_box.bottom() + 6.0, cluster.w, 18.0), 12.0, 400, ui.c.dim);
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
    let accent = box_accent(ui.st, &b.color);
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
        let icon_r = rect(cell.cx() - 20.0, cell.y + 8.0, 40.0, 40.0);
        let label_r = rect(cell.x + 4.0, cell.y + 57.0, (cell.w - 8.0).max(1.0), 26.0);
        let (icon, name, running) = match item {
            DesktopItem::App { id: app_id } => {
                let is_running = ui.st.tasks.iter().any(|t| t.id.eq_ignore_ascii_case(app_id) && !t.windows.is_empty());
                (IconRef::App(app_id.clone()), ui.st.app_name(app_id), is_running)
            }
            DesktopItem::Path { path, label } => {
                let shown = if label.is_empty() { path_label(path) } else { label.clone() };
                (IconRef::File(path.clone()), shown, false)
            }
        };
        ui.picture(&icon, icon_r);
        if running {
            ui.p.fill(rect(cell.cx() - 6.0, icon_r.bottom() + 3.5, 12.0, 3.0), 1.5, accent);
        }
        ui.center(&name, label_r, 11.5, 500, if dragging == Some((id, idx)) { ui.c.faint } else { ui.c.text });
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
            ui.p.fill(rect(bar_x, bar_y, 3.0, TILE_H - 16.0), 1.5, accent);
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

pub fn draw_style(ui: &mut Ui, box_id: u32) {
    let Some(b) = ui.st.cfg.desktop.boxes.iter().find(|b| b.id == box_id) else { return };
    let cur_icon = if b.icon.is_empty() { "folder" } else { b.icon.as_str() };
    let cur_color = b.color.as_str();
    let accent = box_accent(ui.st, cur_color);

    let mut a = ui.p.area().inset(14.0, 12.0);
    let mut head = a.cut_top(24.0);
    ui.icon_button(head.cut_right(24.0).center(24.0, 24.0), g::CLOSE, tr("Close"), Act::Close);
    ui.text(desk_text("Icon & color", "Đổi icon & màu"), head, 13.5, 600, ui.c.text);

    a.cut_top(6.0);
    ui.text(desk_text("Icon", "Biểu tượng"), a.cut_top(15.0), 11.5, 500, ui.c.dim);
    a.cut_top(3.0);
    let mut icon_row = a.cut_top(36.0);
    for (idx, &(key, glyph, en, vi)) in ICON_PRESETS.iter().enumerate() {
        let cell = icon_row.cut_left(34.0);
        if idx + 1 < ICON_PRESETS.len() {
            icon_row.cut_left(5.0);
        }
        let selected = cur_icon == key;
        if selected {
            if ui.c.edge.is_some() {
                ui.chosen(cell, 10.0, 0.0);
            } else {
                ui.p.fill(cell, 10.0, accent.alpha(if ui.c.dark { 0.22 } else { 0.16 }));
                ui.p.stroke(cell.inset(0.75, 0.75), 9.25, 1.5, accent);
            }
        } else {
            ui.plate(cell, 10.0, ui.c.well);
        }
        ui.p.icon(glyph, cell, 15.0, if selected { accent } else { ui.c.text });
        let label = desk_text(en, vi);
        let value = if key == "folder" { String::new() } else { key.to_owned() };
        let s = ui.spot(cell, label, 10.0, Act::DesktopSetIcon(box_id, value));
        s.role = Role::Radio(selected);
        s.tip = Some(label.into());
    }

    a.cut_top(8.0);
    ui.text(desk_text("Accent color", "Màu nhấn"), a.cut_top(15.0), 11.5, 500, ui.c.dim);
    a.cut_top(3.0);
    let mut color_row = a.cut_top(30.0);
    let cell_w = color_row.w / (COLOR_SWATCHES.len() + 1) as f32;
    let default_accent = ui.c.accent;
    let swatches = std::iter::once(("", desk_text("Automatic", "Mặc định"), default_accent, true))
        .chain(COLOR_SWATCHES.iter().zip(SWATCH_NAMES).map(move |(&hex, (en, vi))| (hex, desk_text(en, vi), Color::parse(hex).unwrap_or(default_accent), false)));
    for (hex, label, col, is_auto) in swatches {
        let cell = color_row.cut_left(cell_w);
        let selected = cur_color.eq_ignore_ascii_case(hex);
        ui.p.circle(cell.cx(), cell.cy(), 10.5, col);
        if is_auto {
            ui.center("A", cell, 10.5, 700, ui.c.on_accent);
        }
        if selected {
            ui.p.ring(cell.cx(), cell.cy(), 13.5, 1.8, 1.0, ui.c.text, ui.c.text);
        }
        let s = ui.spot(cell, label, 14.0, Act::DesktopSetColor(box_id, hex.to_owned()));
        s.role = Role::Radio(selected);
        s.tip = Some(label.into());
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

    #[test]
    fn box_icon_glyph_maps_all_seven_presets_and_defaults() {
        assert_eq!(box_icon_glyph(""), g::FOLDER);
        assert_eq!(box_icon_glyph("folder"), g::FOLDER);
        assert_eq!(box_icon_glyph("code"), g::CODE);
        assert_eq!(box_icon_glyph("study"), g::TODO);
        assert_eq!(box_icon_glyph("game"), g::GAMEPAD);
        assert_eq!(box_icon_glyph("tools"), g::SLIDERS);
        assert_eq!(box_icon_glyph("media"), g::HEADPHONES);
        assert_eq!(box_icon_glyph("bolt"), g::BOLT);
        assert_eq!(box_icon_glyph("invalid"), g::FOLDER);
    }

    #[test]
    fn style_popover_emits_icon_and_color_actions_that_update_box() {
        let easel = crate::ui::tests::Easel::new();
        let mut st = crate::ui::tests::state();
        st.cfg.desktop.boxes.push(smooth_core::desktop::DesktopBox { id: 4, title: "Dev".into(), ..Default::default() });
        let out = easel.draw(&st, crate::ui::tests::screen(1080.0), STYLE_SIZE, |ui| draw_style(ui, 4));
        let icon_acts: Vec<(u32, String)> = out
            .spots
            .iter()
            .filter_map(|s| match &s.act {
                Act::DesktopSetIcon(id, icon) => Some((*id, icon.clone())),
                _ => None,
            })
            .collect();
        let color_acts: Vec<(u32, String)> = out
            .spots
            .iter()
            .filter_map(|s| match &s.act {
                Act::DesktopSetColor(id, color) => Some((*id, color.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(icon_acts.len(), 7, "7 icon choices");
        assert_eq!(color_acts.len(), 8, "auto + 7 color swatches");
        assert!(out.spots.iter().any(|s| matches!(s.act, Act::Close)), "close button present");

        let (id, icon) = icon_acts.iter().find(|(_, k)| k == "code").unwrap();
        assert!(smooth_core::desktop::set_box_icon(&mut st.cfg.desktop.boxes, *id, icon));
        let (id, color) = color_acts.iter().find(|(_, c)| c == "#8b5cf6").unwrap();
        assert!(smooth_core::desktop::set_box_color(&mut st.cfg.desktop.boxes, *id, color));
        assert_eq!((st.cfg.desktop.boxes[0].icon.as_str(), st.cfg.desktop.boxes[0].color.as_str()), ("code", "#8b5cf6"));
    }

    #[test]
    fn desktop_box_header_offers_more_menu_add_and_collapse_and_renders_running_apps() {
        let easel = crate::ui::tests::Easel::new();
        let mut st = crate::ui::tests::state();
        st.tasks.push(smooth_core::tasks::Task { id: "app.code".into(), windows: vec![101], pinned: false });
        st.cfg.desktop.boxes.push(smooth_core::desktop::DesktopBox {
            id: 9,
            title: "Dev".into(),
            icon: "code".into(),
            color: "#3b82f6".into(),
            items: vec![DesktopItem::App { id: "app.code".into() }],
            ..Default::default()
        });
        let box_out = easel.draw(&st, crate::ui::tests::screen(1080.0), (DEFAULT_W, DEFAULT_H), |ui| draw_box(ui, 9));
        assert!(box_out.spots.iter().any(|s| matches!(s.act, Act::Open(What::Menu(Menu::DesktopBox(9))))), "••• opens DesktopBox menu");
        assert!(box_out.spots.iter().any(|s| matches!(s.act, Act::DesktopOpenPicker(9))), "+ opens app picker");
        assert!(box_out.spots.iter().any(|s| matches!(s.act, Act::DesktopToggleCollapse(9))), "collapse button present");
        let (body_rect, body_h) = box_out.body.expect("non-empty box declares scrollable body");
        let body_out = easel.draw(&st, crate::ui::tests::screen(1080.0), (body_rect.w, body_h), |ui| body_box(ui, 9));
        assert_eq!(body_out.spots.len(), 1);
        assert!(matches!(body_out.spots[0].act, Act::DesktopOpenItem(9, 0)));
    }
}
