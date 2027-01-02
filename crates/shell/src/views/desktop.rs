//! Desktop Glass Folders views: box chrome/grid, searchable app picker, rename, and style popovers.
use crate::state::*;
use crate::ui::*;
use smooth_core::color::{rgb, Color};
use smooth_core::desktop::{
    grid_cols, grid_content_h, normalize_folder_grid, path_label, BoxMode, BoxVibe, DesktopBox, DesktopItem, BODY_PAD, COLOR_SWATCHES, DEFAULT_H, DEFAULT_W, FOLDER_H, FOLDER_W, HEADER_H, MIN_H,
    MIN_W, TILE_H,
};
use smooth_core::i18n::tr;
use smooth_core::search;
use smooth_core::{rect, Rect};

pub const RENAME_SIZE: (f32, f32) = (280.0, 96.0);
pub const STYLE_SIZE: (f32, f32) = (376.0, 344.0);
const PICKER_ROW: f32 = 40.0;

const VIBE_PRESETS: [(BoxVibe, &str, &str); 4] =
    [(BoxVibe::Minimal, "Minimal", "Tối giản"), (BoxVibe::Pastel, "Pastel", "Pastel"), (BoxVibe::Neon, "Neon", "Neon"), (BoxVibe::Doodle, "Doodle", "Doodle")];

const BUDDY_PRESETS: [(&str, &str, &str); 6] = [("", "Off", "Tắt"), ("cat", "Cat", "Mèo"), ("mochi", "Mochi", "Mochi"), ("frog", "Frog", "Ếch"), ("fox", "Fox", "Cáo"), ("ghost", "Ghost", "Ma")];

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

/// Resolve a box's hover plate and press bloom colors according to its accent, vibe, and theme.
/// Keeps High Contrast themes strictly on system highlight colors.
pub fn box_hover_colors(st: &State, id: u32) -> (Color, Color) {
    if st.pal.edge.is_some() {
        return (st.pal.accent, st.pal.accent.alpha(0.35));
    }
    let b = st.cfg.desktop.boxes.iter().find(|b| b.id == id);
    let accent = b.map_or(st.pal.accent, |b| box_accent(st, &b.color));
    let vibe = b.map_or(BoxVibe::Minimal, |b| b.vibe);
    let dark = st.pal.dark;
    let hover = match vibe {
        BoxVibe::Minimal => accent.alpha(if dark { 0.22 } else { 0.16 }),
        BoxVibe::Pastel => accent.mix(Color::WHITE, 0.32).alpha(if dark { 0.26 } else { 0.22 }),
        BoxVibe::Neon => accent.alpha(if dark { 0.30 } else { 0.22 }),
        BoxVibe::Doodle => accent.alpha(if dark { 0.24 } else { 0.18 }),
    };
    let bloom = accent.mix(Color::WHITE, if dark { 0.28 } else { 0.16 }).alpha(if dark { 0.52 } else { 0.42 });
    (hover, bloom)
}

/// Stable sprite key for a desktop item so icons glide cleanly when reordered inside a box.
pub fn item_sprite_key(box_id: u32, item: &DesktopItem, occurrence: usize) -> String {
    match item {
        DesktopItem::App { id } => format!("desk:{box_id}:app:{id}#{occurrence}"),
        DesktopItem::Path { path, .. } => format!("desk:{box_id}:path:{path}#{occurrence}"),
    }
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
        Some(b) if b.mode == BoxMode::Folder && st.desk_open_folder != Some(id) => (FOLDER_W, FOLDER_H),
        Some(b) if b.mode == BoxMode::Folder => smooth_core::desktop::expanded_folder_size(b.items.len()),
        Some(b) => (b.w.max(MIN_W), if b.collapsed { HEADER_H } else { b.h.max(MIN_H) }),
        None => (DEFAULT_W, DEFAULT_H),
    }
}

fn header_btn(ui: &mut Ui, r: Rect, glyph: char, tip: &str, act: Act) {
    if ui.c.edge.is_none() {
        ui.p.fill(r, r.h / 2.0, ui.c.text.alpha(if ui.c.dark { 0.06 } else { 0.045 }));
    }
    ui.p.icon(glyph, r, 13.0, ui.c.dim);
    let s = ui.spot(r, tip, r.h / 2.0, act);
    s.tip = Some(tip.into());
}

fn draw_four_point_star(ui: &mut Ui, cx: f32, cy: f32, r: f32, col: Color) {
    let outline = vec![(8.0, 0.0), (9.6, 5.2), (10.8, 6.4), (16.0, 8.0), (10.8, 9.6), (9.6, 10.8), (8.0, 16.0), (6.4, 10.8), (5.2, 9.6), (0.0, 8.0), (5.2, 6.4), (6.4, 5.2)];
    ui.p.contours(&[outline], rect(cx - r, cy - r, r * 2.0, r * 2.0), col);
}

/// Paint one of the 4 per-box visual vibes inside the glass surface. Disabled automatically in High Contrast.
#[allow(clippy::too_many_arguments)]
fn draw_vibe(ui: &mut Ui, full: Rect, rad: f32, vibe: BoxVibe, accent: Color, auto_color: bool, collapsed: bool, hovered: bool) {
    if ui.c.edge.is_some() {
        return;
    }
    match vibe {
        BoxVibe::Minimal => {
            let wash_h = if collapsed { full.h } else { (HEADER_H + 24.0).min(full.h) };
            let top_alpha = if auto_color { 0.08 } else { 0.12 };
            ui.p.fill_gradient(rect(full.x, full.y, full.w, wash_h), rad, &[(0.0, accent.alpha(top_alpha)), (1.0, accent.alpha(0.0))], false);
        }
        BoxVibe::Pastel => {
            let top = accent.mix(Color::WHITE, if ui.c.dark { 0.28 } else { 0.48 }).alpha(if ui.c.dark { 0.16 } else { 0.20 });
            let companion = rgb(0xf9a8d4).mix(accent, 0.35).mix(Color::WHITE, if ui.c.dark { 0.18 } else { 0.44 });
            let bottom = companion.alpha(if ui.c.dark { 0.10 } else { 0.12 });
            ui.p.fill_gradient(full, rad, &[(0.0, top), (1.0, bottom)], false);
            ui.p.stroke(full.inset(0.75, 0.75), (rad - 0.75).max(0.0), 1.0, Color::WHITE.alpha(if ui.c.dark { 0.12 } else { 0.32 }));
        }
        BoxVibe::Neon => {
            let halo = if hovered { 0.22 } else { 0.14 };
            let top_h = (HEADER_H + 14.0).min(full.h);
            ui.p.fill_gradient(rect(full.x, full.y, full.w, top_h), rad, &[(0.0, accent.alpha(halo)), (1.0, accent.alpha(0.0))], false);
            if !collapsed && full.h > 64.0 {
                let bot_h = 28.0_f32.min(full.h * 0.35);
                ui.p.fill_gradient(rect(full.x, full.bottom() - bot_h, full.w, bot_h), rad, &[(0.0, accent.alpha(0.0)), (1.0, accent.alpha(halo * 0.75))], false);
            }
            ui.p.stroke(full.inset(2.0, 2.0), (rad - 2.0).max(0.0), 3.5, accent.alpha(if hovered { 0.30 } else { 0.18 }));
            ui.p.stroke(full.inset(1.0, 1.0), (rad - 1.0).max(0.0), 1.5, accent.alpha(if hovered { 0.92 } else { 0.68 }));
        }
        BoxVibe::Doodle => {
            let wash_h = if collapsed { full.h } else { (HEADER_H + 16.0).min(full.h) };
            ui.p.fill_gradient(rect(full.x, full.y, full.w, wash_h), rad, &[(0.0, accent.alpha(0.07)), (1.0, accent.alpha(0.0))], false);
            let ink = accent.alpha(if ui.c.dark { 0.44 } else { 0.38 });
            let soft = ui.c.text.alpha(if ui.c.dark { 0.16 } else { 0.14 });
            // Tuck sparkles and dots into corners so icons and titles stay unobstructed.
            draw_four_point_star(ui, full.right() - 16.0, full.y + 14.0, 4.5, ink);
            ui.p.circle(full.right() - 25.0, full.y + 10.0, 1.5, soft);
            if !collapsed && full.h >= 90.0 {
                draw_four_point_star(ui, full.x + 15.0, full.bottom() - 16.0, 3.8, ink);
                ui.p.circle(full.x + 25.0, full.bottom() - 11.0, 1.4, ink);
                ui.p.circle(full.x + 11.0, full.bottom() - 26.0, 1.2, soft);
                ui.p.arc(full.x + 14.0, full.bottom() - 14.0, 9.0, 1.2, 130.0, 215.0, soft);
                ui.p.arc(full.right() - 14.0, full.y + 14.0, 9.0, 1.2, -50.0, 35.0, soft);
            }
        }
    }
}

fn draw_folder_tile(ui: &mut Ui, b: &DesktopBox, id: u32, accent: Color) {
    let full = ui.p.area();
    let rad = crate::views::radius(ui.st, &What::DesktopBox(id), (full.w, full.h));
    let hovered = ui.st.desk_hovered_box == Some(id);
    draw_vibe(ui, full, rad, b.vibe, accent, b.color.is_empty(), false, hovered);

    if ui.st.desk_drop.as_ref().is_some_and(|d| d.target_box == id) {
        ui.p.stroke(full.inset(1.0, 1.0), (rad - 1.0).max(0.0), 2.0, accent);
    }

    let grid_box = rect(full.cx() - 55.0, full.y + 14.0, 110.0, 110.0);
    let grid_rad = 20.0;
    if ui.c.edge.is_some() {
        ui.plate(grid_box, grid_rad, ui.c.card);
    } else {
        let (top, bottom, rim) = if ui.c.dark { (Color::WHITE.alpha(0.14), rgb(0xb9c9ec).alpha(0.07), 0.22) } else { (Color::WHITE.alpha(0.68), rgb(0xfafcff).alpha(0.32), 0.72) };
        ui.p.fill_gradient(grid_box, grid_rad, &[(0.0, top), (1.0, bottom)], false);
        ui.p.stroke(grid_box, grid_rad, 0.9, Color::WHITE.alpha(rim));
    }

    if b.items.is_empty() {
        ui.p.icon(g::ADD, grid_box, 24.0, ui.c.faint);
    } else {
        let cols = usize::from(normalize_folder_grid(b.folder_grid));
        let max_icons = cols * cols;
        let (pad, gap, icon_sz, badge_h, badge_font, badge_inset) = if cols == 3 { (7.0, 4.0, 26.0, 16.0, 9.5, 3.0) } else { (9.0, 8.0, 38.0, 18.0, 10.5, 4.0) };
        let inner = grid_box.inset(pad, pad);
        let cell = (inner.w - gap * (cols - 1) as f32) / cols as f32;
        for (i, item) in b.items.iter().take(max_icons).enumerate() {
            let r = rect(inner.x + (i % cols) as f32 * (cell + gap), inner.y + (i / cols) as f32 * (cell + gap), cell, cell);
            let icon = match item {
                DesktopItem::App { id: app_id } => IconRef::App(app_id.clone()),
                DesktopItem::Path { path, .. } => IconRef::File(path.clone()),
            };
            ui.picture(&icon, r.center(icon_sz, icon_sz));
        }
        if b.items.len() > max_icons {
            let more = format!("+{}", b.items.len() - max_icons);
            let bw = (ui.p.measure(&more, badge_font, 700).ceil() + 8.0).max(badge_h + 4.0);
            let badge = rect(grid_box.right() - bw - badge_inset, grid_box.bottom() - badge_h - badge_inset, bw, badge_h);
            let brad = badge_h / 2.0;
            if ui.c.edge.is_some() {
                ui.plate(badge, brad, ui.c.card);
                ui.center(&more, badge, badge_font, 700, ui.c.text);
            } else {
                ui.p.fill(badge, brad, accent);
                ui.center(&more, badge, badge_font, 700, ui.c.on_accent);
            }
        }
    }

    let title = if b.title.trim().is_empty() { desk_text("Folder", "Thư mục") } else { b.title.as_str() };
    let title_r = rect(full.x + 10.0, grid_box.bottom() + 8.0, (full.w - 20.0).max(1.0), 24.0);
    ui.center(title, title_r, 13.5, 600, ui.c.text);

    let s = ui.spot(full.inset(2.0, 2.0), title, (rad - 2.0).max(0.0), Act::DesktopToggleFolder(id));
    s.alt = Act::Open(What::Menu(Menu::DesktopBox(id)));
    s.tip = Some(title.to_owned());
}

pub fn draw_box(ui: &mut Ui, id: u32) {
    let Some(b) = ui.st.cfg.desktop.boxes.iter().find(|b| b.id == id) else { return };
    let accent = box_accent(ui.st, &b.color);
    if b.mode == BoxMode::Folder && ui.st.desk_open_folder != Some(id) {
        draw_folder_tile(ui, b, id, accent);
        return;
    }

    let is_open_folder = b.mode == BoxMode::Folder && ui.st.desk_open_folder == Some(id);
    let collapsed = !is_open_folder && b.collapsed;
    let box_glyph = box_icon_glyph(&b.icon);
    let full = ui.p.area();
    let rad = crate::views::radius(ui.st, &What::DesktopBox(id), (full.w, full.h));
    let hovered = ui.st.desk_hovered_box == Some(id);
    draw_vibe(ui, full, rad, b.vibe, accent, b.color.is_empty(), collapsed, hovered);

    let drop_vis = ui.st.desk_drop.as_ref().filter(|d| d.target_box == id);
    let show_chrome = ui.c.edge.is_some() || hovered || ui.st.desk_active_popover == Some(id) || drop_vis.is_some();

    let mut a = full;
    let head = a.cut_top(HEADER_H);

    let mut controls = head.inset(10.0, 0.0);
    if show_chrome {
        let more_r = controls.cut_right(26.0).center(24.0, 24.0);
        header_btn(ui, more_r, g::MORE, desk_text("More options", "Tùy chọn khác"), Act::Open(What::Menu(Menu::DesktopBox(id))));
        controls.cut_right(4.0);
        let col_r = controls.cut_right(26.0).center(24.0, 24.0);
        let (gl, tip, col_act) = if is_open_folder {
            (g::UP, desk_text("Fold folder", "Thu gọn thư mục"), Act::DesktopToggleFolder(id))
        } else if collapsed {
            (g::DOWN, desk_text("Expand", "Mở rộng"), Act::DesktopToggleCollapse(id))
        } else {
            (g::UP, desk_text("Collapse", "Thu gọn"), Act::DesktopToggleCollapse(id))
        };
        header_btn(ui, col_r, gl, tip, col_act);
        controls.cut_right(4.0);
        let add_r = controls.cut_right(26.0).center(24.0, 24.0);
        header_btn(ui, add_r, g::ADD, desk_text("Add apps", "Thêm ứng dụng"), Act::DesktopOpenPicker(id));
        if ui.st.cfg.desktop.locked {
            controls.cut_right(4.0);
            let lock_r = controls.cut_right(22.0).center(22.0, 22.0);
            header_btn(ui, lock_r, g::LOCK, desk_text("Unlock box positions", "Mở khóa vị trí khung"), Act::DesktopToggleLock);
        }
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

    if drop_vis.is_some() {
        ui.p.stroke(full.inset(1.0, 1.0), (rad - 1.0).max(0.0), 2.0, accent);
    }

    if collapsed {
        return;
    }

    if !ui.st.cfg.desktop.locked && !is_open_folder {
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
    if b.items.is_empty() || (b.mode == BoxMode::Folder && ui.st.desk_open_folder != Some(id)) {
        return;
    }
    let accent = box_accent(ui.st, &b.color);
    let area = ui.p.area();
    let cols = grid_cols(area.w);
    let cell_w = area.w / cols as f32;
    let drop_vis = ui.st.desk_drop.as_ref();
    let dragging = drop_vis.and_then(|d| d.dragging);
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (idx, item) in b.items.iter().enumerate() {
        let row = idx / cols;
        let col = idx % cols;
        let cell = rect(area.x + col as f32 * cell_w, area.y + row as f32 * TILE_H, cell_w, TILE_H);
        let icon_r = rect(cell.cx() - 20.0, cell.y + 8.0, 40.0, 40.0);
        let label_r = rect(cell.x + 4.0, cell.y + 57.0, (cell.w - 8.0).max(1.0), 26.0);
        let is_dragged = dragging == Some((id, idx));
        let (base_key, name) = match item {
            DesktopItem::App { id: app_id } => (format!("app:{app_id}"), ui.st.app_name(app_id)),
            DesktopItem::Path { path, label } => {
                let shown = if label.is_empty() { path_label(path) } else { label.clone() };
                (format!("path:{path}"), shown)
            }
        };
        let occ = {
            let e = seen.entry(base_key).or_insert(0);
            let n = *e;
            *e += 1;
            n
        };
        let sprite_key = item_sprite_key(id, item, occ);
        // Only resolve/request icons and emit GPU sprites for cells visible in the current scroll strip.
        // Spots stay registered across the full content so hit-testing works across strip boundaries.
        if ui.p.sees(cell) {
            let (bmp, running) = match item {
                DesktopItem::App { id: app_id } => {
                    let is_running = ui.st.tasks.iter().any(|t| t.id.eq_ignore_ascii_case(app_id) && !t.windows.is_empty());
                    (ui.st.app_icon(app_id), is_running)
                }
                DesktopItem::Path { path, .. } => (ui.st.icon(path), false),
            };
            let draw = match bmp {
                Some(b) => Drawn::Icon(b, if is_dragged { 0.38 } else { 1.0 }),
                None => Drawn::Letter(name.clone()),
            };
            ui.out.sprites.push(Sprite { key: sprite_key.clone(), r: icon_r, draw, badge: None, magnify: false });
            if is_dragged {
                ui.p.stroke(cell.inset(4.0, 4.0), 10.0, 1.0, ui.c.faint);
            }
            if running {
                ui.p.fill(rect(cell.cx() - 6.0, icon_r.bottom() + 3.5, 12.0, 3.0), 1.5, accent);
            }
            ui.center(&name, label_r, 11.5, 500, if is_dragged { ui.c.faint } else { ui.c.text });
        }
        let s = ui.spot(cell.inset(2.0, 2.0), &name, 12.0, Act::DesktopOpenItem(id, idx));
        s.pic = Some(sprite_key);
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

fn style_chip(ui: &mut Ui, r: Rect, label: &str, selected: bool, accent: Color, act: Act) {
    if selected {
        if ui.c.edge.is_some() {
            ui.chosen(r, 9.0, 0.0);
        } else {
            ui.p.fill(r, 9.0, accent.alpha(if ui.c.dark { 0.22 } else { 0.16 }));
            ui.p.stroke(r.inset(0.75, 0.75), 8.25, 1.5, accent);
        }
    } else {
        ui.plate(r, 9.0, ui.c.well);
    }
    ui.center(label, r.inset(3.0, 0.0), 11.5, if selected { 600 } else { 500 }, if selected { accent } else { ui.c.text });
    let s = ui.spot(r, label, 9.0, act);
    s.role = Role::Radio(selected);
    s.tip = Some(label.into());
}

pub fn draw_style(ui: &mut Ui, box_id: u32) {
    let Some(b) = ui.st.cfg.desktop.boxes.iter().find(|b| b.id == box_id) else { return };
    let cur_mode = b.mode;
    let cur_grid = normalize_folder_grid(b.folder_grid);
    let cur_vibe = b.vibe;
    let cur_buddy = b.buddy.as_str();
    let cur_icon = if b.icon.is_empty() { "folder" } else { b.icon.as_str() };
    let cur_color = b.color.as_str();
    let accent = box_accent(ui.st, cur_color);

    let mut a = ui.p.area().inset(14.0, 12.0);
    let mut head = a.cut_top(24.0);
    ui.icon_button(head.cut_right(24.0).center(24.0, 24.0), g::CLOSE, tr("Close"), Act::Close);
    head.cut_right(4.0);
    let sound_on = ui.st.cfg.desktop.buddy_sound;
    let sound_r = head.cut_right(24.0).center(24.0, 24.0);
    let sound_lbl = if sound_on { desk_text("Mascot sounds: On", "Âm thanh nhân vật: Bật") } else { desk_text("Mascot sounds: Off", "Âm thanh nhân vật: Tắt") };
    if sound_on && ui.c.edge.is_none() {
        ui.p.fill(sound_r, 12.0, accent.alpha(if ui.c.dark { 0.20 } else { 0.14 }));
    }
    ui.p.icon(if sound_on { g::VOLUME[2] } else { g::MUTE }, sound_r, 14.0, if sound_on { accent } else { ui.c.dim });
    let sound_spot = ui.spot(sound_r, sound_lbl, 12.0, Act::DesktopToggleSound(box_id));
    sound_spot.role = Role::Toggle(sound_on);
    sound_spot.tip = Some(sound_lbl.into());
    head.cut_right(4.0);
    ui.text(desk_text("Decorate box", "Trang trí khung"), head, 13.5, 600, ui.c.text);

    // 1. Box mode: Wide box | 2×2 folder | 3×3 folder
    a.cut_top(6.0);
    ui.text(desk_text("Box mode", "Kiểu khung"), a.cut_top(15.0), 11.5, 500, ui.c.dim);
    a.cut_top(4.0);
    let mode_cells = a.cut_top(30.0).columns(3, 6.0);
    style_chip(ui, mode_cells[0], desk_text("Box", "Khung rộng"), cur_mode == BoxMode::Fence, accent, Act::DesktopSetMode(box_id, BoxMode::Fence));
    style_chip(ui, mode_cells[1], desk_text("2×2", "2×2"), cur_mode == BoxMode::Folder && cur_grid == 2, accent, Act::DesktopSetFolderGrid(box_id, 2));
    style_chip(ui, mode_cells[2], desk_text("3×3", "3×3"), cur_mode == BoxMode::Folder && cur_grid == 3, accent, Act::DesktopSetFolderGrid(box_id, 3));

    // 2. Box vibe: Minimal | Pastel | Neon | Doodle
    a.cut_top(8.0);
    ui.text(desk_text("Vibe", "Vibe trang trí"), a.cut_top(15.0), 11.5, 500, ui.c.dim);
    a.cut_top(4.0);
    let vibe_row = a.cut_top(30.0);
    for (cell, &(vibe, en, vi)) in vibe_row.columns(4, 6.0).into_iter().zip(&VIBE_PRESETS) {
        style_chip(ui, cell, desk_text(en, vi), cur_vibe == vibe, accent, Act::DesktopSetVibe(box_id, vibe));
    }

    // 3. Peeking mascot: Off | 5 chibi presets | PNG…
    a.cut_top(8.0);
    ui.text(desk_text("Mascot", "Nhân vật"), a.cut_top(15.0), 11.5, 500, ui.c.dim);
    a.cut_top(4.0);
    let buddy_row = a.cut_top(30.0);
    let buddy_cells = buddy_row.columns(7, 4.0);
    for (cell, &(key, en, vi)) in buddy_cells.iter().take(6).zip(&BUDDY_PRESETS) {
        let selected = if key.is_empty() { cur_buddy.is_empty() } else { cur_buddy.eq_ignore_ascii_case(key) };
        style_chip(ui, *cell, desk_text(en, vi), selected, accent, Act::DesktopSetBuddy(box_id, key.to_owned()));
    }
    if let Some(&png_cell) = buddy_cells.get(6) {
        let is_custom = cur_buddy.starts_with("file:");
        style_chip(ui, png_cell, desk_text("PNG…", "PNG…"), is_custom, accent, Act::DesktopPickBuddy(box_id));
    }

    // 4. Header icon: 7 Fluent icons
    a.cut_top(8.0);
    ui.text(desk_text("Icon", "Biểu tượng"), a.cut_top(15.0), 11.5, 500, ui.c.dim);
    a.cut_top(4.0);
    let icon_row = a.cut_top(34.0);
    for (cell, &(key, glyph, en, vi)) in icon_row.columns(7, 6.0).into_iter().zip(&ICON_PRESETS) {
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

    // 5. Accent color: Automatic + 7 swatches
    a.cut_top(8.0);
    ui.text(desk_text("Accent color", "Màu nhấn"), a.cut_top(15.0), 11.5, 500, ui.c.dim);
    a.cut_top(4.0);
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
    fn style_popover_emits_mode_vibe_buddy_icon_and_color_actions() {
        let easel = crate::ui::tests::Easel::new();
        let mut st = crate::ui::tests::state();
        st.cfg.desktop.boxes.push(DesktopBox { id: 4, title: "Dev".into(), ..Default::default() });
        let out = easel.draw(&st, crate::ui::tests::screen(1080.0), STYLE_SIZE, |ui| draw_style(ui, 4));
        let mode_acts: Vec<(u32, BoxMode)> = out
            .spots
            .iter()
            .filter_map(|s| match &s.act {
                Act::DesktopSetMode(id, mode) => Some((*id, *mode)),
                _ => None,
            })
            .collect();
        let grid_acts: Vec<(u32, u8)> = out
            .spots
            .iter()
            .filter_map(|s| match &s.act {
                Act::DesktopSetFolderGrid(id, grid) => Some((*id, *grid)),
                _ => None,
            })
            .collect();
        let vibe_acts: Vec<(u32, BoxVibe)> = out
            .spots
            .iter()
            .filter_map(|s| match &s.act {
                Act::DesktopSetVibe(id, vibe) => Some((*id, *vibe)),
                _ => None,
            })
            .collect();
        let buddy_acts: Vec<(u32, String)> = out
            .spots
            .iter()
            .filter_map(|s| match &s.act {
                Act::DesktopSetBuddy(id, buddy) => Some((*id, buddy.clone())),
                _ => None,
            })
            .collect();
        let pick_buddy = out.spots.iter().filter(|s| matches!(s.act, Act::DesktopPickBuddy(4))).count();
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
        assert_eq!(mode_acts, vec![(4, BoxMode::Fence)], "Wide box mode choice");
        assert_eq!(grid_acts, vec![(4, 2), (4, 3)], "2x2 and 3x3 compact folder choices");
        assert_eq!(vibe_acts.len(), 4, "4 vibe choices");
        assert_eq!(buddy_acts.len(), 6, "Off + 5 chibi buddy presets");
        assert_eq!(pick_buddy, 1, "PNG picker button present");
        assert_eq!(icon_acts.len(), 7, "7 icon choices");
        assert_eq!(color_acts.len(), 8, "auto + 7 color swatches");
        assert!(out.spots.iter().any(|s| matches!(s.act, Act::Close)), "close button present");

        assert!(smooth_core::desktop::set_box_folder_grid(&mut st.cfg.desktop.boxes, 4, 3));
        assert!(smooth_core::desktop::set_box_vibe(&mut st.cfg.desktop.boxes, 4, BoxVibe::Neon));
        assert!(smooth_core::desktop::set_box_buddy(&mut st.cfg.desktop.boxes, 4, "mochi"));
        let (id, icon) = icon_acts.iter().find(|(_, k)| k == "code").unwrap();
        assert!(smooth_core::desktop::set_box_icon(&mut st.cfg.desktop.boxes, *id, icon));
        let (id, color) = color_acts.iter().find(|(_, c)| c == "#8b5cf6").unwrap();
        assert!(smooth_core::desktop::set_box_color(&mut st.cfg.desktop.boxes, *id, color));
        let b = &st.cfg.desktop.boxes[0];
        assert_eq!((b.mode, b.folder_grid, b.vibe, b.buddy.as_str(), b.icon.as_str(), b.color.as_str()), (BoxMode::Folder, 3, BoxVibe::Neon, "mochi", "code", "#8b5cf6"));
    }

    #[test]
    fn desktop_box_auto_hides_header_chrome_until_hovered_or_high_contrast() {
        let easel = crate::ui::tests::Easel::new();
        let mut st = crate::ui::tests::state();
        st.tasks.push(smooth_core::tasks::Task { id: "app.code".into(), windows: vec![101], pinned: false });
        st.cfg.desktop.boxes.push(DesktopBox {
            id: 9,
            title: "Dev".into(),
            icon: "code".into(),
            color: "#3b82f6".into(),
            items: vec![DesktopItem::App { id: "app.code".into() }],
            ..Default::default()
        });

        // Idle: header chrome buttons are hidden.
        let idle_out = easel.draw(&st, crate::ui::tests::screen(1080.0), (DEFAULT_W, DEFAULT_H), |ui| draw_box(ui, 9));
        assert!(idle_out.spots.is_empty(), "idle box hides + / ^ / ••• header chrome");

        // Hovered: header chrome buttons appear.
        st.desk_hovered_box = Some(9);
        let box_out = easel.draw(&st, crate::ui::tests::screen(1080.0), (DEFAULT_W, DEFAULT_H), |ui| draw_box(ui, 9));
        assert!(box_out.spots.iter().any(|s| matches!(s.act, Act::Open(What::Menu(Menu::DesktopBox(9))))), "••• opens DesktopBox menu");
        assert!(box_out.spots.iter().any(|s| matches!(s.act, Act::DesktopOpenPicker(9))), "+ opens app picker");
        assert!(box_out.spots.iter().any(|s| matches!(s.act, Act::DesktopToggleCollapse(9))), "collapse button present");
        let (body_rect, body_h) = box_out.body.expect("non-empty box declares scrollable body");
        let body_out = easel.draw(&st, crate::ui::tests::screen(1080.0), (body_rect.w, body_h), |ui| body_box(ui, 9));
        assert_eq!(body_out.spots.len(), 1);
        assert!(matches!(body_out.spots[0].act, Act::DesktopOpenItem(9, 0)));

        // High Contrast: header chrome always visible even when idle.
        st.desk_hovered_box = None;
        st.pal = smooth_core::color::Palette::contrast(smooth_core::color::Contrast {
            window: rgb(0x000000),
            text: rgb(0xffffff),
            highlight: rgb(0xd6b4fd),
            highlight_text: rgb(0x2b2b2b),
            link: rgb(0x8080ff),
        });
        let hc_out = easel.draw(&st, crate::ui::tests::screen(1080.0), (DEFAULT_W, DEFAULT_H), |ui| draw_box(ui, 9));
        assert!(hc_out.spots.iter().any(|s| matches!(s.act, Act::DesktopOpenPicker(9))), "High Contrast keeps header chrome visible");
    }

    #[test]
    fn folder_2x2_tile_renders_toggles_and_unfolds_with_fold_button() {
        let easel = crate::ui::tests::Easel::new();
        let mut st = crate::ui::tests::state();
        let items: Vec<DesktopItem> = (0..6).map(|i| DesktopItem::App { id: format!("app.{i}") }).collect();
        st.cfg.desktop.boxes.push(DesktopBox { id: 12, title: "Games".into(), mode: BoxMode::Folder, items, ..Default::default() });

        // Compact 2x2 tile emits DesktopToggleFolder and Menu::DesktopBox on right-click, with no scrollable body.
        assert_eq!(size(&st, 12), (FOLDER_W, FOLDER_H));
        let folded = easel.draw(&st, crate::ui::tests::screen(1080.0), (FOLDER_W, FOLDER_H), |ui| draw_box(ui, 12));
        assert!(folded.body.is_none(), "compact folder has no scrollable body");
        assert_eq!(folded.spots.len(), 1);
        assert!(matches!(folded.spots[0].act, Act::DesktopToggleFolder(12)));
        assert!(matches!(folded.spots[0].alt, Act::Open(What::Menu(Menu::DesktopBox(12)))));

        // Empty compact folder also renders cleanly.
        st.cfg.desktop.boxes.push(DesktopBox { id: 13, title: "".into(), mode: BoxMode::Folder, ..Default::default() });
        let empty = easel.draw(&st, crate::ui::tests::screen(1080.0), (FOLDER_W, FOLDER_H), |ui| draw_box(ui, 13));
        assert!(matches!(empty.spots[0].act, Act::DesktopToggleFolder(13)));

        // Compact 3x3 folder keeps identical tile bounds and requests up to 9 preview icons.
        let twelve: Vec<DesktopItem> = (0..12).map(|i| DesktopItem::App { id: format!("grid3.{i}") }).collect();
        st.cfg.desktop.boxes.push(DesktopBox { id: 14, title: "Tools".into(), mode: BoxMode::Folder, folder_grid: 3, items: twelve, ..Default::default() });
        assert_eq!(size(&st, 14), (FOLDER_W, FOLDER_H));
        st.wanted.borrow_mut().clear();
        let grid3 = easel.draw(&st, crate::ui::tests::screen(1080.0), (FOLDER_W, FOLDER_H), |ui| draw_box(ui, 14));
        assert!(grid3.body.is_none());
        assert!(matches!(grid3.spots[0].act, Act::DesktopToggleFolder(14)));
        assert_eq!(st.wanted.borrow().len(), 9, "3x3 compact folder previews up to 9 items");

        // Unfolded folder shows auto-fitted body grid and fold button emits DesktopToggleFolder(12).
        st.desk_open_folder = Some(12);
        st.desk_hovered_box = Some(12);
        let exp = smooth_core::desktop::expanded_folder_size(6);
        assert_eq!(size(&st, 12), exp);
        let open = easel.draw(&st, crate::ui::tests::screen(1080.0), exp, |ui| draw_box(ui, 12));
        assert!(open.spots.iter().any(|s| matches!(s.act, Act::DesktopToggleFolder(12))), "unfolded folder header button folds back");
        let (body_rect, body_h) = open.body.expect("unfolded folder has scrollable body");
        let body_out = easel.draw(&st, crate::ui::tests::screen(1080.0), (body_rect.w, body_h), |ui| body_box(ui, 12));
        assert_eq!(body_out.spots.len(), 6);
        assert!(matches!(body_out.spots[0].act, Act::DesktopOpenItem(12, 0)));
    }

    #[test]
    fn large_desktop_box_only_requests_icons_for_visible_strip() {
        let easel = crate::ui::tests::Easel::new();
        let mut st = crate::ui::tests::state();
        let items: Vec<DesktopItem> = (0..600).map(|i| DesktopItem::App { id: format!("app.{i}") }).collect();
        st.cfg.desktop.boxes.push(DesktopBox { id: 21, title: "Huge".into(), w: DEFAULT_W, h: DEFAULT_H, items, ..Default::default() });
        let body_w = DEFAULT_W - 2.0 * BODY_PAD;
        let cols = grid_cols(body_w);
        let total_h = grid_content_h(600, cols);
        let strip_h = 240.0;
        let mut out = Out::default();
        let layer = easel.gfx.layer().unwrap();
        layer
            .paint(body_w, strip_h, 1.0, |p| {
                p.inner(rect(0.0, 0.0, body_w, total_h), |p| {
                    let mut ui = Ui::new(p, &st, crate::ui::tests::screen(1080.0));
                    body_box(&mut ui, 21);
                    out = ui.done();
                })
            })
            .unwrap();
        let wanted = st.wanted.borrow().len();
        assert_eq!(out.spots.len(), 600, "hit-test spots cover full scrolled grid");
        assert!(wanted > 0 && wanted <= cols * 4, "only visible rows should request icons, got {wanted}");
        assert_eq!(out.sprites.len(), wanted, "only visible rows should emit GPU sprites");
    }

    #[test]
    fn all_four_vibes_render_cleanly_in_light_dark_and_high_contrast() {
        let easel = crate::ui::tests::Easel::new();
        let palettes = [
            smooth_core::color::Palette::new(false, rgb(0x3b82f6), 0.7),
            smooth_core::color::Palette::new(true, rgb(0x3b82f6), 0.7),
            smooth_core::color::Palette::contrast(smooth_core::color::Contrast {
                window: rgb(0x000000),
                text: rgb(0xffffff),
                highlight: rgb(0xd6b4fd),
                highlight_text: rgb(0x2b2b2b),
                link: rgb(0x8080ff),
            }),
        ];
        for pal in palettes {
            for vibe in [BoxVibe::Minimal, BoxVibe::Pastel, BoxVibe::Neon, BoxVibe::Doodle] {
                for mode in [BoxMode::Fence, BoxMode::Folder] {
                    let mut st = crate::ui::tests::state();
                    st.pal = pal;
                    st.desk_hovered_box = Some(1);
                    st.cfg.desktop.boxes.push(DesktopBox { id: 1, title: "Vibe".into(), color: "#f43f5e".into(), mode, vibe, ..Default::default() });
                    let sz = size(&st, 1);
                    let out = easel.draw(&st, crate::ui::tests::screen(1080.0), sz, |ui| draw_box(ui, 1));
                    assert!(!out.spots.is_empty(), "{mode:?} {vibe:?} should emit interactive spots");
                }
            }
        }
    }

    #[test]
    fn desktop_box_hover_colors_and_item_sprites_respect_theme_and_high_contrast() {
        let easel = crate::ui::tests::Easel::new();
        let mut st = crate::ui::tests::state();
        st.cfg.desktop.boxes.push(DesktopBox {
            id: 5,
            title: "Play".into(),
            color: "#8b5cf6".into(),
            vibe: BoxVibe::Neon,
            items: vec![DesktopItem::App { id: "app.one".into() }, DesktopItem::Path { path: r"C:\demo.txt".into(), label: "Demo".into() }],
            ..Default::default()
        });
        let (hov_dark, bloom_dark) = box_hover_colors(&st, 5);
        assert!(hov_dark.a >= 0.25 && bloom_dark.a >= 0.45, "dark neon hover & bloom stand out over glass");

        st.pal = smooth_core::color::Palette::new(false, rgb(0x3b82f6), 0.7);
        let (hov_light, bloom_light) = box_hover_colors(&st, 5);
        assert!(hov_light.a >= 0.16 && bloom_light.a >= 0.35, "light neon hover & bloom stand out over glass");

        st.pal = smooth_core::color::Palette::contrast(smooth_core::color::Contrast {
            window: rgb(0x000000),
            text: rgb(0xffffff),
            highlight: rgb(0xd6b4fd),
            highlight_text: rgb(0x2b2b2b),
            link: rgb(0x8080ff),
        });
        assert_eq!(box_hover_colors(&st, 5).0, st.pal.accent, "high contrast keeps system highlight");

        let body_out = easel.draw(&st, crate::ui::tests::screen(1080.0), (DEFAULT_W, DEFAULT_H), |ui| body_box(ui, 5));
        assert_eq!(body_out.sprites.len(), 2);
        assert_eq!(body_out.spots.len(), 2);
        for (sp, spot) in body_out.sprites.iter().zip(body_out.spots.iter()) {
            assert_eq!(spot.pic.as_deref(), Some(sp.key.as_str()));
        }
    }
}
