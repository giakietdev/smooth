//! Pure data model, geometry, and item operations for Desktop Glass Folders.
use crate::{rect, Rect};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const DEFAULT_SNAP: f32 = 12.0;
pub const DEFAULT_OPACITY: f32 = 0.34;
pub const MIN_OPACITY: f32 = 0.10;
pub const MAX_OPACITY: f32 = 0.85;
pub const ALLOWED_ICONS: [&str; 7] = ["folder", "code", "study", "game", "tools", "media", "bolt"];
pub const ALLOWED_BUDDIES: [&str; 5] = ["cat", "mochi", "frog", "fox", "ghost"];
pub const COLOR_SWATCHES: [&str; 7] = ["#3b82f6", "#14b8a6", "#22c55e", "#f59e0b", "#f43f5e", "#8b5cf6", "#64748b"];
pub const HEADER_H: f32 = 42.0;
pub const MIN_W: f32 = 216.0;
pub const MIN_H: f32 = 168.0;
pub const FOLDER_W: f32 = 148.0;
pub const FOLDER_H: f32 = 164.0;
pub const FOLDER_GAP: f32 = 12.0;
pub const DEFAULT_FOLDER_GRID: u8 = 2;
pub const TILE_W: f32 = 88.0;
pub const TILE_H: f32 = 92.0;
pub const DEFAULT_W: f32 = 312.0;
pub const DEFAULT_H: f32 = 264.0;
pub const BODY_PAD: f32 = 12.0;
pub const CASCADE_STEP: f32 = 28.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopCfg {
    pub enabled: bool,
    pub hidden: bool,
    pub locked: bool,
    pub toggle_key: bool,
    pub buddy_sound: bool,
    pub snap: f32,
    pub opacity: f32,
    pub boxes: Vec<DesktopBox>,
}

impl Default for DesktopCfg {
    fn default() -> Self {
        Self { enabled: false, hidden: false, locked: false, toggle_key: true, buddy_sound: true, snap: DEFAULT_SNAP, opacity: DEFAULT_OPACITY, boxes: vec![] }
    }
}

fn step_id(id: u32) -> u32 {
    match id.wrapping_add(1) {
        0 => 1,
        n => n,
    }
}

/// Allocate an unused non-zero ID starting at `start` with wraparound (`u32::MAX -> 1`).
/// Guaranteed to terminate in at most `used.len() + 1` steps.
fn alloc_id(used: &HashSet<u32>, start: u32) -> u32 {
    let mut cand = if start == 0 { 1 } else { start };
    for _ in 0..=used.len() {
        if !used.contains(&cand) {
            return cand;
        }
        cand = step_id(cand);
    }
    1
}

impl DesktopCfg {
    /// Next unused non-zero box id.
    pub fn next_id(&self) -> u32 {
        let used: HashSet<u32> = self.boxes.iter().map(|b| b.id).filter(|&id| id != 0).collect();
        let start = self.boxes.iter().map(|b| b.id).max().map_or(1, step_id);
        alloc_id(&used, start)
    }

    pub fn repair(&mut self) {
        self.snap = if self.snap.is_finite() { self.snap.clamp(0.0, 48.0).round() } else { DEFAULT_SNAP };
        self.opacity = if self.opacity.is_finite() { self.opacity.clamp(MIN_OPACITY, MAX_OPACITY) } else { DEFAULT_OPACITY };
        let mut used = HashSet::with_capacity(self.boxes.len());
        let mut needs_id = Vec::new();
        for (i, b) in self.boxes.iter().enumerate() {
            if b.id == 0 || !used.insert(b.id) {
                needs_id.push(i);
            }
        }
        let mut cursor = used.iter().copied().max().map_or(1, step_id);
        for i in needs_id {
            let id = alloc_id(&used, cursor);
            used.insert(id);
            self.boxes[i].id = id;
            cursor = step_id(id);
        }
        for b in &mut self.boxes {
            if !b.x.is_finite() {
                b.x = 40.0;
            }
            if !b.y.is_finite() {
                b.y = 40.0;
            }
            b.w = if b.w.is_finite() { b.w.max(MIN_W) } else { DEFAULT_W };
            b.h = if b.h.is_finite() { b.h.max(MIN_H) } else { DEFAULT_H };
            b.icon = normalize_icon(&b.icon);
            b.color = normalize_color(&b.color);
            b.folder_grid = normalize_folder_grid(b.folder_grid);
            b.buddy = normalize_buddy(&b.buddy);
            b.items.retain(|item| match item {
                DesktopItem::App { id } => !id.trim().is_empty(),
                DesktopItem::Path { path, .. } => !path.trim().is_empty(),
            });
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BoxMode {
    #[default]
    Fence,
    Folder,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BoxVibe {
    #[default]
    Minimal,
    Pastel,
    Neon,
    Doodle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopBox {
    pub id: u32,
    pub title: String,
    /// Stable monitor key (`MonitorName.path` or fallback device name).
    pub monitor: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub collapsed: bool,
    /// Optional theme icon key (`""` = default `"folder"`).
    pub icon: String,
    /// Optional `#rrggbb` accent hex (`""` = system accent).
    pub color: String,
    /// Display mode: full glass fence or compact phone-style 2x2/3x3 folder tile.
    pub mode: BoxMode,
    /// Compact folder preview grid side length (`2` for 2×2, `3` for 3×3).
    pub folder_grid: u8,
    /// Per-box visual decoration preset.
    pub vibe: BoxVibe,
    /// Optional peeking mascot (`""` = off, one of `ALLOWED_BUDDIES`, or `"file:<normalized_path>"`).
    pub buddy: String,
    pub items: Vec<DesktopItem>,
}

impl Default for DesktopBox {
    fn default() -> Self {
        Self {
            id: 0,
            title: String::new(),
            monitor: String::new(),
            x: 40.0,
            y: 40.0,
            w: DEFAULT_W,
            h: DEFAULT_H,
            collapsed: false,
            icon: String::new(),
            color: String::new(),
            mode: BoxMode::default(),
            folder_grid: DEFAULT_FOLDER_GRID,
            vibe: BoxVibe::default(),
            buddy: String::new(),
            items: vec![],
        }
    }
}

/// Normalize a box icon key to `""` or one of `ALLOWED_ICONS`.
pub fn normalize_icon(raw: &str) -> String {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || ALLOWED_ICONS.contains(&s.as_str()) {
        s
    } else {
        String::new()
    }
}

/// Normalize a box accent color to `""` or a canonical lowercase `#rrggbb` string.
pub fn normalize_color(raw: &str) -> String {
    let s = raw.trim();
    if !s.starts_with('#') {
        return String::new();
    }
    crate::color::Color::parse(s).map(|c| c.hex()).unwrap_or_default()
}

/// Normalize a compact folder preview grid side length to `2` (2×2) or `3` (3×3).
pub fn normalize_folder_grid(raw: u8) -> u8 {
    match raw {
        3 => 3,
        _ => DEFAULT_FOLDER_GRID,
    }
}

/// Normalize a box mascot key to `""`, a lowercase preset in `ALLOWED_BUDDIES`, or `"file:<normalized_path>"`.
pub fn normalize_buddy(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.get(..5).is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:")) {
        let norm = normalize_path(&s[5..]);
        return if norm.is_empty() { String::new() } else { format!("file:{norm}") };
    }
    let lower = s.to_ascii_lowercase();
    if ALLOWED_BUDDIES.contains(&lower.as_str()) {
        lower
    } else {
        String::new()
    }
}

/// Update the normalized icon key on `box_id`. Returns `true` when the box existed and changed.
pub fn set_box_icon(boxes: &mut [DesktopBox], box_id: u32, icon: &str) -> bool {
    let Some(b) = boxes.iter_mut().find(|b| b.id == box_id) else { return false };
    let next = normalize_icon(icon);
    if b.icon == next {
        return false;
    }
    b.icon = next;
    true
}

/// Update the normalized `#rrggbb` color on `box_id`. Returns `true` when the box existed and changed.
pub fn set_box_color(boxes: &mut [DesktopBox], box_id: u32, color: &str) -> bool {
    let Some(b) = boxes.iter_mut().find(|b| b.id == box_id) else { return false };
    let next = normalize_color(color);
    if b.color == next {
        return false;
    }
    b.color = next;
    true
}

/// Update the display mode on `box_id`. Returns `true` when the box existed and changed.
pub fn set_box_mode(boxes: &mut [DesktopBox], box_id: u32, mode: BoxMode) -> bool {
    let Some(b) = boxes.iter_mut().find(|b| b.id == box_id) else { return false };
    if b.mode == mode {
        return false;
    }
    b.mode = mode;
    true
}

/// Switch `box_id` to `BoxMode::Folder` with the normalized preview grid (`2` or `3`).
/// Returns `true` when the box existed and either `mode` or `folder_grid` changed.
pub fn set_box_folder_grid(boxes: &mut [DesktopBox], box_id: u32, grid: u8) -> bool {
    let Some(b) = boxes.iter_mut().find(|b| b.id == box_id) else { return false };
    let next_grid = normalize_folder_grid(grid);
    if b.mode == BoxMode::Folder && b.folder_grid == next_grid {
        return false;
    }
    b.mode = BoxMode::Folder;
    b.folder_grid = next_grid;
    true
}

/// Update the visual vibe on `box_id`. Returns `true` when the box existed and changed.
pub fn set_box_vibe(boxes: &mut [DesktopBox], box_id: u32, vibe: BoxVibe) -> bool {
    let Some(b) = boxes.iter_mut().find(|b| b.id == box_id) else { return false };
    if b.vibe == vibe {
        return false;
    }
    b.vibe = vibe;
    true
}

/// Update the normalized mascot key on `box_id`. Returns `true` when the box existed and changed.
pub fn set_box_buddy(boxes: &mut [DesktopBox], box_id: u32, buddy: &str) -> bool {
    let Some(b) = boxes.iter_mut().find(|b| b.id == box_id) else { return false };
    let next = normalize_buddy(buddy);
    if b.buddy == next {
        return false;
    }
    b.buddy = next;
    true
}

impl DesktopBox {
    /// Current visible bounds in monitor-relative DIP (header-only when collapsed).
    pub fn rect(&self) -> Rect {
        rect(self.x, self.y, self.w, if self.collapsed { HEADER_H } else { self.h })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum DesktopItem {
    App { id: String },
    Path { path: String, label: String },
}

/// Round `v` to the nearest multiple of `step` when `step > 1.0`, else to the nearest integer.
pub fn snap(v: f32, step: f32) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    if step > 1.0 && step.is_finite() {
        (v / step).round() * step
    } else {
        v.round()
    }
}

/// Keep a box at least `MIN_W` wide, `HEADER_H` (or `MIN_H`) tall, and within `work`.
pub fn clamp_box(r: Rect, work: Rect, collapsed: bool) -> Rect {
    let max_w = work.w.max(MIN_W);
    let max_h = work.h.max(MIN_H);
    let w = if r.w.is_finite() { r.w } else { DEFAULT_W }.clamp(MIN_W, max_w);
    let h = if collapsed { HEADER_H } else { if r.h.is_finite() { r.h } else { DEFAULT_H }.clamp(MIN_H, max_h) };
    let max_x = (work.right() - w).max(work.x);
    let max_y = (work.bottom() - h).max(work.y);
    let x = if r.x.is_finite() { r.x } else { work.x }.clamp(work.x, max_x);
    let y = if r.y.is_finite() { r.y } else { work.y }.clamp(work.y, max_y);
    rect(x.round(), y.round(), w.round(), h.round())
}

/// Compact `FOLDER_W × FOLDER_H` tile bounds anchored at `(b.x, b.y)` and clamped strictly inside `work`.
pub fn folder_rect(b: &DesktopBox, work: Rect) -> Rect {
    let wx = if work.x.is_finite() { work.x } else { 0.0 };
    let wy = if work.y.is_finite() { work.y } else { 0.0 };
    let ww = if work.w.is_finite() { work.w.max(0.0) } else { FOLDER_W };
    let wh = if work.h.is_finite() { work.h.max(0.0) } else { FOLDER_H };
    let w = FOLDER_W.min(ww).round().min(ww);
    let h = FOLDER_H.min(wh).round().min(wh);
    let max_x = (wx + ww - w).max(wx);
    let max_y = (wy + wh - h).max(wy);
    let x = if b.x.is_finite() { b.x.round() } else { wx }.clamp(wx, max_x);
    let y = if b.y.is_finite() { b.y.round() } else { wy }.clamp(wy, max_y);
    rect(x, y, w, h)
}

/// Auto-fitted expanded folder dimensions `(w, h)` in DIP based on `item_count`.
///
/// Decoupled from `DesktopBox.{w, h}` so folders expand tightly without wasted blank cells:
/// `0` -> empty drop prompt, `1..=2` -> 2×1, `3` -> 3×1, `4` -> 2×2, `5..=6` -> 3×2,
/// `7..=8` -> 4×2, `9` -> 3×3, `10+` -> 4×3 (scrollable beyond 12 items).
pub fn expanded_folder_size(item_count: usize) -> (f32, f32) {
    if item_count == 0 {
        return (248.0, 176.0);
    }
    let (cols, rows) = match item_count {
        1..=2 => (2usize, 1usize),
        3 => (3, 1),
        4 => (2, 2),
        5..=6 => (3, 2),
        7..=8 => (4, 2),
        9 => (3, 3),
        _ => (4, 3),
    };
    let w = match cols {
        2 => 224.0,
        3 => 292.0,
        _ => 380.0,
    };
    let h = (HEADER_H + 2.0 * BODY_PAD + rows as f32 * TILE_H).max(MIN_H);
    (w, h)
}

/// Intersection area in DIP² between two rectangles (`0.0` when disjoint or touching).
pub fn rect_overlap_area(a: Rect, b: Rect) -> f32 {
    let ox = (a.right().min(b.right()) - a.x.max(b.x)).max(0.0);
    let oy = (a.bottom().min(b.bottom()) - a.y.max(b.y)).max(0.0);
    ox * oy
}

/// Shortest Euclidean distance in DIP between edges of `a` and `b` (`0.0` when overlapping or touching).
pub fn rect_edge_distance(a: Rect, b: Rect) -> f32 {
    let dx = (a.x.max(b.x) - a.right().min(b.right())).max(0.0);
    let dy = (a.y.max(b.y) - a.bottom().min(b.bottom())).max(0.0);
    dx.hypot(dy)
}

/// Spring-unfolded folder bounds auto-fitted to `b.items.len()`, anchored toward free space away
/// from `others` (leaving a breathing gap of `FOLDER_GAP` when possible), and clamped 100% inside `work`.
pub fn smart_expanded_folder_rect(b: &DesktopBox, others: &[Rect], work: Rect) -> Rect {
    let anchor = folder_rect(b, work);
    let wx = if work.x.is_finite() { work.x } else { 0.0 };
    let wy = if work.y.is_finite() { work.y } else { 0.0 };
    let (raw_w, raw_h) = expanded_folder_size(b.items.len());
    let ww = if work.w.is_finite() { work.w.max(0.0) } else { raw_w };
    let wh = if work.h.is_finite() { work.h.max(0.0) } else { raw_h };
    let w = raw_w.min(ww).round().min(ww);
    let h = raw_h.min(wh).round().min(wh);
    let max_x = (wx + ww - w).max(wx);
    let max_y = (wy + wh - h).max(wy);
    let clamp_pos = |x: f32, y: f32| rect(x.round().clamp(wx, max_x), y.round().clamp(wy, max_y), w, h);

    let centered = clamp_pos(anchor.cx() - w / 2.0, anchor.cy() - h / 2.0);
    if others.is_empty() {
        return centered;
    }

    let mut xs = vec![anchor.cx() - w / 2.0, anchor.x, anchor.right() - w];
    let mut ys = vec![anchor.cy() - h / 2.0, anchor.y, anchor.bottom() - h];
    let max_nudge = 24.0;
    for &o in others {
        let right_clear = o.right() + FOLDER_GAP;
        if right_clear >= anchor.x - (w - anchor.w).max(0.0) && right_clear <= anchor.x + max_nudge {
            xs.push(right_clear);
        }
        let left_clear = o.x - FOLDER_GAP - w;
        if left_clear <= anchor.right() - w + (w - anchor.w).max(0.0) && left_clear >= anchor.right() - w - max_nudge {
            xs.push(left_clear);
        }
        let down_clear = o.bottom() + FOLDER_GAP;
        if down_clear >= anchor.y - (h - anchor.h).max(0.0) && down_clear <= anchor.y + max_nudge {
            ys.push(down_clear);
        }
        let up_clear = o.y - FOLDER_GAP - h;
        if up_clear <= anchor.bottom() - h + (h - anchor.h).max(0.0) && up_clear >= anchor.bottom() - h - max_nudge {
            ys.push(up_clear);
        }
    }

    let anchor_area = (anchor.w * anchor.h).max(1.0);
    let score = |cand: Rect| -> (u64, u64, u64, u64) {
        let overlap: f32 = others.iter().map(|&o| rect_overlap_area(cand, o)).sum();
        let crowded: f32 = others
            .iter()
            .map(|&o| {
                let padded = rect(o.x - FOLDER_GAP, o.y - FOLDER_GAP, o.w + 2.0 * FOLDER_GAP, o.h + 2.0 * FOLDER_GAP);
                rect_overlap_area(cand, padded)
            })
            .sum();
        let deficit = (anchor_area - rect_overlap_area(cand, anchor)).max(0.0);
        let dist = (cand.cx() - centered.cx()).hypot(cand.cy() - centered.cy());
        (overlap.round() as u64, crowded.round() as u64, deficit.round() as u64, (dist * 10.0).round() as u64)
    };

    let mut best = centered;
    let mut best_score = score(centered);
    for &x in &xs {
        for &y in &ys {
            let cand = clamp_pos(x, y);
            // Keep the expanded folder anchored to its tile so it never teleports away.
            if rect_overlap_area(cand, anchor) < anchor_area * 0.5 {
                continue;
            }
            let s = score(cand);
            if s < best_score {
                best = cand;
                best_score = s;
            }
        }
    }
    best
}

/// Spring-unfolded folder bounds auto-fitted to `b.items.len()`, centered around `folder_rect(b, work)`
/// and clamped 100% inside `work`.
pub fn expanded_folder_rect(b: &DesktopBox, work: Rect) -> Rect {
    smart_expanded_folder_rect(b, &[], work)
}

/// Pick a non-overlapping staggered starting rectangle on `monitor` within `work`.
pub fn cascade_rect(existing: &[DesktopBox], monitor: &str, work: Rect) -> Rect {
    let margin = 32.0;
    let base_x = work.x + margin;
    let base_y = work.y + margin;
    let mut col_shift = 0.0;
    let mut cand = clamp_box(rect(base_x, base_y, DEFAULT_W, DEFAULT_H), work, false);
    for _ in 0..32 {
        let overlaps = existing.iter().any(|b| b.monitor == monitor && (b.x - cand.x).abs() < 16.0 && (b.y - cand.y).abs() < 16.0);
        if !overlaps {
            break;
        }
        let next_x = cand.x + CASCADE_STEP;
        let next_y = cand.y + CASCADE_STEP;
        if next_x + cand.w > work.right() || next_y + cand.h > work.bottom() {
            col_shift += CASCADE_STEP * 2.0;
            let wrapped_x = base_x + col_shift;
            cand = if wrapped_x + cand.w > work.right() {
                clamp_box(rect(base_x, base_y, DEFAULT_W, DEFAULT_H), work, false)
            } else {
                clamp_box(rect(wrapped_x, base_y, DEFAULT_W, DEFAULT_H), work, false)
            };
        } else {
            cand = clamp_box(rect(next_x, next_y, DEFAULT_W, DEFAULT_H), work, false);
        }
    }
    cand
}

/// Number of icon columns that fit in `inner_w`, always at least 2.
pub fn grid_cols(inner_w: f32) -> usize {
    ((inner_w.max(0.0) / TILE_W).floor() as usize).max(2)
}

/// Total scrollable content height for `count` items across `cols` columns.
pub fn grid_content_h(count: usize, cols: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    count.div_ceil(cols.max(1)) as f32 * TILE_H
}

/// Grid insertion slot at `(rel_x, rel_y)` inside the body, clamped to `0..=count`.
pub fn slot_at(rel_x: f32, rel_y: f32, cols: usize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let cols = cols.max(1);
    let col = ((rel_x.max(0.0) / TILE_W).floor() as usize).min(cols - 1);
    let row = (rel_y.max(0.0) / TILE_H).floor() as usize;
    (row * cols + col).min(count)
}

/// Trim whitespace/quotes and trailing slashes (preserving drive roots such as `C:\`).
pub fn normalize_path(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let stripped = trimmed.trim_end_matches(['\\', '/']);
    if stripped.len() == 2 && stripped.as_bytes()[0].is_ascii_alphabetic() && stripped.as_bytes()[1] == b':' {
        format!("{stripped}\\")
    } else {
        stripped.to_owned()
    }
}

/// Short display label derived from a filesystem path, stripping `.lnk`/`.exe` when non-empty.
pub fn path_label(path: &str) -> String {
    let norm = normalize_path(path);
    if norm.is_empty() {
        return String::new();
    }
    if norm.len() == 3 && norm.as_bytes()[0].is_ascii_alphabetic() && norm.as_bytes()[1] == b':' {
        return norm;
    }
    let name = norm.rsplit(['\\', '/']).next().unwrap_or(&norm);
    let lower = name.to_ascii_lowercase();
    for ext in [".lnk", ".exe"] {
        if lower.ends_with(ext) && name.len() > ext.len() {
            return name[..name.len() - ext.len()].to_owned();
        }
    }
    name.to_owned()
}

fn item_matches(a: &DesktopItem, b: &DesktopItem) -> bool {
    match (a, b) {
        (DesktopItem::App { id: x }, DesktopItem::App { id: y }) => x.eq_ignore_ascii_case(y),
        (DesktopItem::Path { path: x, .. }, DesktopItem::Path { path: y, .. }) => x.eq_ignore_ascii_case(y),
        _ => false,
    }
}

/// Add an app by id if non-empty and not already present (case-insensitive).
pub fn add_app(items: &mut Vec<DesktopItem>, id: &str) -> bool {
    let id = id.trim();
    if id.is_empty() {
        return false;
    }
    let cand = DesktopItem::App { id: id.to_owned() };
    if items.iter().any(|existing| item_matches(existing, &cand)) {
        return false;
    }
    items.push(cand);
    true
}

/// Normalize and add filesystem paths, skipping empties and case-insensitive duplicates.
pub fn add_paths(items: &mut Vec<DesktopItem>, paths: &[String]) -> usize {
    let mut added = 0;
    for raw in paths {
        let norm = normalize_path(raw);
        if norm.is_empty() {
            continue;
        }
        let label = path_label(&norm);
        let cand = DesktopItem::Path { path: norm, label };
        if items.iter().any(|existing| item_matches(existing, &cand)) {
            continue;
        }
        items.push(cand);
        added += 1;
    }
    added
}

pub fn remove_item(items: &mut Vec<DesktopItem>, index: usize) -> Option<DesktopItem> {
    (index < items.len()).then(|| items.remove(index))
}

/// Move an item from `from` to `to` within the same box.
pub fn move_item_within(items: &mut Vec<DesktopItem>, from: usize, to: usize) -> bool {
    if from >= items.len() {
        return false;
    }
    let target = to.min(items.len() - 1);
    if from == target {
        return false;
    }
    let item = items.remove(from);
    items.insert(target, item);
    true
}

/// Move an item from `from` into visual insertion gap `slot` (`0..=items.len()`) within the same box.
/// Matches the insertion bar drawn to the left of `slot` (or right of the last item when `slot == items.len()`).
pub fn move_item_to_slot(items: &mut Vec<DesktopItem>, from: usize, slot: usize) -> bool {
    if from >= items.len() {
        return false;
    }
    let slot = slot.min(items.len());
    if slot == from || slot == from + 1 {
        return false;
    }
    let item = items.remove(from);
    let target = if from < slot { slot - 1 } else { slot };
    items.insert(target, item);
    true
}

/// Move an item from `src[from]` into `dst` at `to`, rejecting out-of-bounds or duplicate targets.
pub fn move_item_between(src: &mut Vec<DesktopItem>, from: usize, dst: &mut Vec<DesktopItem>, to: usize) -> bool {
    if from >= src.len() {
        return false;
    }
    if dst.iter().any(|existing| item_matches(existing, &src[from])) {
        return false;
    }
    let item = src.remove(from);
    let target = to.min(dst.len());
    dst.insert(target, item);
    true
}

/// Move `src_idx` from `src_box` into `dst_box` at `dst_slot`, rejecting same-box, missing boxes, OOB, or duplicates.
pub fn transfer_box_item(boxes: &mut [DesktopBox], src_box: u32, src_idx: usize, dst_box: u32, dst_slot: usize) -> bool {
    if src_box == dst_box {
        return false;
    }
    let Some(si) = boxes.iter().position(|b| b.id == src_box) else { return false };
    let Some(di) = boxes.iter().position(|b| b.id == dst_box) else { return false };
    if si < di {
        let (left, right) = boxes.split_at_mut(di);
        move_item_between(&mut left[si].items, src_idx, &mut right[0].items, dst_slot)
    } else {
        let (left, right) = boxes.split_at_mut(si);
        move_item_between(&mut right[0].items, src_idx, &mut left[di].items, dst_slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_rounds_to_grid_or_integer_and_handles_nan() {
        assert_eq!(snap(0.0, DEFAULT_SNAP), 0.0);
        assert_eq!(snap(17.9, DEFAULT_SNAP), 12.0);
        assert_eq!(snap(18.0, DEFAULT_SNAP), 24.0);
        assert_eq!(snap(-19.0, DEFAULT_SNAP), -24.0);
        assert_eq!(snap(17.4, 0.0), 17.0);
        assert_eq!(snap(17.6, 1.0), 18.0);
        assert_eq!(snap(f32::NAN, DEFAULT_SNAP), 0.0);
        assert_eq!(snap(25.4, f32::INFINITY), 25.0);
    }

    #[test]
    fn clamp_box_enforces_minimums_work_bounds_and_collapsed_height() {
        let work = rect(0.0, 48.0, 1920.0, 1032.0);
        let tiny = clamp_box(rect(-50.0, 10.0, 80.0, 60.0), work, false);
        assert_eq!(tiny, rect(0.0, 48.0, MIN_W, MIN_H));

        let collapsed = clamp_box(rect(1850.0, 1200.0, 300.0, 260.0), work, true);
        assert_eq!(collapsed, rect(1620.0, 1080.0 - HEADER_H, 300.0, HEADER_H));

        let huge = clamp_box(rect(100.0, 100.0, 3000.0, 2000.0), work, false);
        assert_eq!(huge, work);

        let bad = clamp_box(rect(f32::NAN, f32::INFINITY, f32::NAN, f32::NAN), work, false);
        assert_eq!(bad, rect(0.0, 48.0, DEFAULT_W, DEFAULT_H));
    }

    #[test]
    fn cascade_rect_staggers_on_same_monitor_and_ignores_others() {
        let work = rect(0.0, 0.0, 1920.0, 1040.0);
        let first = cascade_rect(&[], "mon-a", work);
        assert_eq!(first, rect(32.0, 32.0, DEFAULT_W, DEFAULT_H));

        let other_mon = DesktopBox { id: 1, monitor: "mon-b".into(), x: first.x, y: first.y, ..Default::default() };
        assert_eq!(cascade_rect(&[other_mon], "mon-a", work), first);

        let same_mon = DesktopBox { id: 2, monitor: "mon-a".into(), x: first.x, y: first.y, ..Default::default() };
        let second = cascade_rect(&[same_mon], "mon-a", work);
        assert_eq!(second, rect(32.0 + CASCADE_STEP, 32.0 + CASCADE_STEP, DEFAULT_W, DEFAULT_H));

        // Wrapping within a compact work area stays clamped inside `work`.
        let small = rect(0.0, 0.0, 420.0, 340.0);
        let existing: Vec<_> = (0..6).map(|i| DesktopBox { id: i + 1, monitor: "mon-a".into(), x: 32.0 + i as f32 * CASCADE_STEP, y: 32.0 + i as f32 * CASCADE_STEP, ..Default::default() }).collect();
        let wrapped = cascade_rect(&existing, "mon-a", small);
        assert!(wrapped.x >= small.x && wrapped.y >= small.y && wrapped.right() <= small.right() && wrapped.bottom() <= small.bottom());
    }

    #[test]
    fn grid_math_and_slot_at_cover_edges() {
        assert_eq!(grid_cols(0.0), 2);
        assert_eq!(grid_cols(184.0), 2);
        assert_eq!(grid_cols(270.0), 3);
        assert_eq!(grid_content_h(0, 3), 0.0);
        assert_eq!(grid_content_h(1, 3), TILE_H);
        assert_eq!(grid_content_h(4, 3), 2.0 * TILE_H);
        assert_eq!(slot_at(10.0, 10.0, 3, 0), 0);
        assert_eq!(slot_at(-5.0, -5.0, 3, 5), 0);
        assert_eq!(slot_at(TILE_W * 1.5, TILE_H * 1.2, 3, 5), 4);
        assert_eq!(slot_at(TILE_W * 10.0, TILE_H * 10.0, 3, 5), 5);
    }

    #[test]
    fn item_crud_dedup_and_transfers() {
        let mut a = vec![];
        assert!(!add_app(&mut a, "  "));
        assert!(add_app(&mut a, "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"));
        assert!(!add_app(&mut a, "microsoft.windowsnotepad_8wekyb3d8bbwe!app"));

        let added = add_paths(&mut a, &[" \"C:\\Tools\\App.EXE\" ".into(), r"c:\tools\app.exe".into(), r"D:\Shortcuts\Notes.lnk".into(), r"D:\Projects\Smooth\".into(), r"C:\".into(), "   ".into()]);
        assert_eq!(added, 4);
        assert_eq!(
            a,
            vec![
                DesktopItem::App { id: "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into() },
                DesktopItem::Path { path: r"C:\Tools\App.EXE".into(), label: "App".into() },
                DesktopItem::Path { path: r"D:\Shortcuts\Notes.lnk".into(), label: "Notes".into() },
                DesktopItem::Path { path: r"D:\Projects\Smooth".into(), label: "Smooth".into() },
                DesktopItem::Path { path: r"C:\".into(), label: r"C:\".into() },
            ]
        );

        assert!(!move_item_within(&mut a, 99, 0));
        assert!(!move_item_within(&mut a, 1, 1));
        assert!(move_item_within(&mut a, 0, 2));
        assert!(matches!(&a[2], DesktopItem::App { .. }));

        let mut slots = vec![DesktopItem::App { id: "a".into() }, DesktopItem::App { id: "b".into() }, DesktopItem::App { id: "c".into() }];
        assert!(!move_item_to_slot(&mut slots, 0, 0), "before self is no-op");
        assert!(!move_item_to_slot(&mut slots, 0, 1), "after self is no-op");
        assert!(move_item_to_slot(&mut slots, 0, 2), "before c lands between b and c");
        assert_eq!(slots, vec![DesktopItem::App { id: "b".into() }, DesktopItem::App { id: "a".into() }, DesktopItem::App { id: "c".into() }]);
        assert!(move_item_to_slot(&mut slots, 0, 3), "end slot moves b after c");
        assert_eq!(slots, vec![DesktopItem::App { id: "a".into() }, DesktopItem::App { id: "c".into() }, DesktopItem::App { id: "b".into() }]);
        assert!(move_item_to_slot(&mut slots, 2, 0), "backward drag to 0 moves b to front");
        assert_eq!(slots, vec![DesktopItem::App { id: "b".into() }, DesktopItem::App { id: "a".into() }, DesktopItem::App { id: "c".into() }]);

        let mut b = vec![DesktopItem::Path { path: r"c:\tools\app.exe".into(), label: "App".into() }];
        assert!(!move_item_between(&mut a, 0, &mut b, 0), "duplicate path rejected");
        assert!(move_item_between(&mut a, 1, &mut b, 99), "appends when target >= len");
        assert_eq!(b.len(), 2);
        assert_eq!(remove_item(&mut b, 99), None);
        assert!(remove_item(&mut b, 1).is_some());

        let mut boxes = vec![
            DesktopBox { id: 1, items: vec![DesktopItem::App { id: "a".into() }, DesktopItem::App { id: "b".into() }], ..Default::default() },
            DesktopBox { id: 2, items: vec![DesktopItem::App { id: "b".into() }], ..Default::default() },
        ];
        assert!(!transfer_box_item(&mut boxes, 1, 0, 1, 1), "same box rejected");
        assert!(!transfer_box_item(&mut boxes, 1, 1, 2, 0), "duplicate in destination rejected");
        assert!(!transfer_box_item(&mut boxes, 1, 9, 2, 0), "oob rejected");
        assert!(!transfer_box_item(&mut boxes, 1, 0, 99, 0), "missing box rejected");
        assert!(transfer_box_item(&mut boxes, 1, 0, 2, 0));
        assert_eq!(boxes[0].items, vec![DesktopItem::App { id: "b".into() }]);
        assert_eq!(boxes[1].items, vec![DesktopItem::App { id: "a".into() }, DesktopItem::App { id: "b".into() }]);
    }

    #[test]
    fn desktop_cfg_repair_fixes_ids_dimensions_and_snap() {
        let mut cfg = DesktopCfg {
            snap: f32::NAN,
            boxes: vec![
                DesktopBox { id: 0, w: 10.0, h: 20.0, items: vec![DesktopItem::App { id: " ".into() }, DesktopItem::App { id: "a".into() }], ..Default::default() },
                DesktopBox { id: 1, x: f32::INFINITY, y: f32::NAN, ..Default::default() },
                DesktopBox { id: 1, ..Default::default() },
            ],
            ..Default::default()
        };
        cfg.repair();
        assert_eq!(cfg.snap, DEFAULT_SNAP);
        let ids: HashSet<u32> = cfg.boxes.iter().map(|b| b.id).collect();
        assert_eq!(ids.len(), 3);
        assert!(!ids.contains(&0));
        assert_eq!((cfg.boxes[0].w, cfg.boxes[0].h, cfg.boxes[0].items.len()), (MIN_W, MIN_H, 1));
        assert_eq!((cfg.boxes[1].x, cfg.boxes[1].y), (40.0, 40.0));
    }

    #[test]
    fn desktop_cfg_repair_and_next_id_handle_u32_max_wraparound() {
        let mut cfg = DesktopCfg {
            boxes: vec![
                DesktopBox { id: u32::MAX, ..Default::default() },
                DesktopBox { id: u32::MAX, ..Default::default() },
                DesktopBox { id: 0, ..Default::default() },
                DesktopBox { id: 1, ..Default::default() },
            ],
            ..Default::default()
        };
        cfg.repair();
        let ids: Vec<u32> = cfg.boxes.iter().map(|b| b.id).collect();
        assert_eq!(ids, vec![u32::MAX, 2, 3, 1]);
        let unique: HashSet<u32> = ids.iter().copied().collect();
        assert_eq!(unique.len(), 4);
        assert!(!unique.contains(&0));

        let next = cfg.next_id();
        assert_ne!(next, 0);
        assert!(!unique.contains(&next));
        assert_eq!(next, 4);
    }

    #[test]
    fn desktop_cfg_opacity_clamps_and_recovers_non_finite() {
        for (raw, expected) in [
            (0.0, MIN_OPACITY),
            (-0.5, MIN_OPACITY),
            (0.18, 0.18),
            (0.56, 0.56),
            (1.0, MAX_OPACITY),
            (f32::NAN, DEFAULT_OPACITY),
            (f32::INFINITY, DEFAULT_OPACITY),
            (f32::NEG_INFINITY, DEFAULT_OPACITY),
        ] {
            let mut cfg = DesktopCfg { opacity: raw, ..Default::default() };
            cfg.repair();
            assert_eq!(cfg.opacity, expected, "raw={raw}");
        }
    }

    #[test]
    fn desktop_box_icon_and_color_repair_and_setters() {
        let mut cfg = DesktopCfg {
            boxes: vec![
                DesktopBox { id: 1, icon: " CODE ".into(), color: " #3B82F6 ".into(), ..Default::default() },
                DesktopBox { id: 2, icon: "unknown-icon".into(), color: "3b82f6".into(), ..Default::default() },
                DesktopBox { id: 3, icon: "media".into(), color: "#zz1122".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        cfg.repair();
        assert_eq!((cfg.boxes[0].icon.as_str(), cfg.boxes[0].color.as_str()), ("code", "#3b82f6"));
        assert_eq!((cfg.boxes[1].icon.as_str(), cfg.boxes[1].color.as_str()), ("", ""));
        assert_eq!((cfg.boxes[2].icon.as_str(), cfg.boxes[2].color.as_str()), ("media", ""));

        assert!(set_box_icon(&mut cfg.boxes, 2, "bolt"));
        assert!(!set_box_icon(&mut cfg.boxes, 2, "bolt"), "unchanged returns false");
        assert!(!set_box_icon(&mut cfg.boxes, 99, "game"), "missing box returns false");
        assert_eq!(cfg.boxes[1].icon, "bolt");

        assert!(set_box_color(&mut cfg.boxes, 2, "#F43F5E"));
        assert_eq!(cfg.boxes[1].color, "#f43f5e");
        assert!(set_box_color(&mut cfg.boxes, 2, "invalid"), "invalid resets to default empty");
        assert_eq!(cfg.boxes[1].color, "");
    }

    #[test]
    fn legacy_toml_without_mode_vibe_buddy_deserializes_with_defaults() {
        let raw = r##"
enabled = true
[[boxes]]
id = 5
title = "Legacy"
monitor = "mon-1"
x = 64.0
y = 80.0
w = 320.0
h = 260.0
collapsed = false
icon = "code"
color = "#3b82f6"
"##;
        let cfg: DesktopCfg = toml::from_str(raw).unwrap();
        assert_eq!(cfg.boxes.len(), 1);
        let b = &cfg.boxes[0];
        assert_eq!(b.mode, BoxMode::Fence);
        assert_eq!(b.folder_grid, DEFAULT_FOLDER_GRID);
        assert_eq!(b.vibe, BoxVibe::Minimal);
        assert_eq!(b.buddy, "");

        let with_new = r#"
[[boxes]]
id = 6
title = "GenZ"
mode = "folder"
folder_grid = 3
vibe = "neon"
buddy = "MOCHI"
"#;
        let mut parsed: DesktopCfg = toml::from_str(with_new).unwrap();
        parsed.repair();
        assert_eq!(parsed.boxes[0].mode, BoxMode::Folder);
        assert_eq!(parsed.boxes[0].folder_grid, 3);
        assert_eq!(parsed.boxes[0].vibe, BoxVibe::Neon);
        assert_eq!(parsed.boxes[0].buddy, "mochi");
    }

    #[test]
    fn normalize_buddy_handles_presets_files_unicode_and_invalid() {
        assert_eq!(normalize_buddy(""), "");
        assert_eq!(normalize_buddy("   "), "");
        for preset in ALLOWED_BUDDIES {
            assert_eq!(normalize_buddy(&format!("  {}  ", preset.to_ascii_uppercase())), preset);
        }
        assert_eq!(normalize_buddy("unknown-pet"), "");
        assert_eq!(normalize_buddy("mèo"), "");
        assert_eq!(normalize_buddy(r#" FILE: "C:\Stickers\cat.png" "#), r"file:C:\Stickers\cat.png");
        assert_eq!(normalize_buddy(r"file:D:\Art\dir\"), r"file:D:\Art\dir");
        assert_eq!(normalize_buddy(r"file:C:\"), r"file:C:\");
        assert_eq!(normalize_buddy("file:   "), "");
        assert_eq!(normalize_buddy("FILE:\"\""), "");
    }

    #[test]
    fn desktop_box_mode_vibe_and_buddy_setters_and_repair() {
        let mut cfg = DesktopCfg {
            boxes: vec![
                DesktopBox { id: 1, buddy: " GHOST ".into(), ..Default::default() },
                DesktopBox { id: 2, buddy: r#"file: "D:\img\pet.png" "#.into(), ..Default::default() },
                DesktopBox { id: 3, buddy: "bogus".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        cfg.repair();
        assert_eq!(cfg.boxes[0].buddy, "ghost");
        assert_eq!(cfg.boxes[1].buddy, r"file:D:\img\pet.png");
        assert_eq!(cfg.boxes[2].buddy, "");

        assert!(set_box_mode(&mut cfg.boxes, 1, BoxMode::Folder));
        assert!(!set_box_mode(&mut cfg.boxes, 1, BoxMode::Folder), "unchanged mode returns false");
        assert!(!set_box_mode(&mut cfg.boxes, 99, BoxMode::Folder), "missing box returns false");
        assert_eq!(cfg.boxes[0].mode, BoxMode::Folder);

        assert!(set_box_folder_grid(&mut cfg.boxes, 1, 3));
        assert!(!set_box_folder_grid(&mut cfg.boxes, 1, 3), "unchanged folder grid returns false");
        assert!(!set_box_folder_grid(&mut cfg.boxes, 99, 3), "missing box returns false");
        assert_eq!((cfg.boxes[0].mode, cfg.boxes[0].folder_grid), (BoxMode::Folder, 3));
        assert!(set_box_folder_grid(&mut cfg.boxes, 2, 99), "out-of-range grid normalizes to 2 and enables Folder mode");
        assert_eq!((cfg.boxes[1].mode, cfg.boxes[1].folder_grid), (BoxMode::Folder, 2));
        cfg.boxes[2].folder_grid = 0;
        cfg.repair();
        assert_eq!(cfg.boxes[2].folder_grid, 2);

        assert!(set_box_vibe(&mut cfg.boxes, 1, BoxVibe::Doodle));
        assert!(!set_box_vibe(&mut cfg.boxes, 1, BoxVibe::Doodle), "unchanged vibe returns false");
        assert!(!set_box_vibe(&mut cfg.boxes, 99, BoxVibe::Neon), "missing box returns false");
        assert_eq!(cfg.boxes[0].vibe, BoxVibe::Doodle);

        assert!(set_box_buddy(&mut cfg.boxes, 3, "FOX"));
        assert!(!set_box_buddy(&mut cfg.boxes, 3, "fox"), "normalized unchanged buddy returns false");
        assert!(!set_box_buddy(&mut cfg.boxes, 99, "cat"), "missing box returns false");
        assert_eq!(cfg.boxes[2].buddy, "fox");
        assert!(set_box_buddy(&mut cfg.boxes, 3, "invalid"));
        assert_eq!(cfg.boxes[2].buddy, "");
    }

    #[test]
    fn folder_rect_and_expanded_folder_rect_clamp_all_corners_and_non_finite() {
        let work = rect(0.0, 48.0, 1920.0, 1032.0);
        let assert_within = |r: Rect, label: &str| {
            assert!(r.x >= work.x, "{label}: x={} < {}", r.x, work.x);
            assert!(r.y >= work.y, "{label}: y={} < {}", r.y, work.y);
            assert!(r.right() <= work.right(), "{label}: right={} > {}", r.right(), work.right());
            assert!(r.bottom() <= work.bottom(), "{label}: bottom={} > {}", r.bottom(), work.bottom());
        };
        let corners = [
            ("top-left", -120.0, -40.0, 220.0, 180.0),
            ("top-right", 1900.0, 10.0, 420.0, 320.0),
            ("bottom-left", -20.0, 1100.0, 360.0, 300.0),
            ("bottom-right", 1880.0, 1050.0, 500.0, 400.0),
            ("center", 900.0, 500.0, 250.0, 200.0),
            ("nan-inf", f32::NAN, f32::INFINITY, f32::NAN, f32::NEG_INFINITY),
        ];
        for (name, x, y, w, h) in corners {
            let b = DesktopBox { id: 1, x, y, w, h, mode: BoxMode::Folder, ..Default::default() };
            let f = folder_rect(&b, work);
            assert_eq!((f.w, f.h), (FOLDER_W, FOLDER_H), "{name} folder size");
            assert_within(f, name);

            let e = expanded_folder_rect(&b, work);
            let (exp_w, exp_h) = expanded_folder_size(b.items.len());
            assert_eq!((e.w, e.h), (exp_w, exp_h), "{name} expanded size");
            assert_within(e, name);
            assert!(e.x <= f.x && e.right() >= f.right() && e.y <= f.y && e.bottom() >= f.bottom(), "{name}: expanded {e:?} must enclose folder {f:?}");
        }

        // Tiny work area still clamps without overflowing.
        let tiny = rect(10.0, 20.0, 100.0, 110.0);
        let b = DesktopBox { id: 2, x: 500.0, y: 500.0, w: 400.0, h: 400.0, ..Default::default() };
        let f = folder_rect(&b, tiny);
        let e = expanded_folder_rect(&b, tiny);
        assert_eq!(f, tiny);
        assert_eq!(e, tiny);
    }

    #[test]
    fn expanded_folder_size_fits_item_counts_tightly() {
        let cases = [(0usize, 2usize, 1usize), (1, 2, 1), (2, 2, 1), (3, 3, 1), (4, 2, 2), (5, 3, 2), (6, 3, 2), (7, 4, 2), (8, 4, 2), (9, 3, 3), (10, 4, 3), (12, 4, 3), (20, 4, 3)];
        for (count, want_cols, want_rows) in cases {
            let (w, h) = expanded_folder_size(count);
            assert!(w >= FOLDER_W && h >= FOLDER_H, "count={count} size ({w},{h}) must enclose compact tile");
            assert_eq!(grid_cols(w - 2.0 * BODY_PAD), want_cols, "count={count} grid columns");
            let body_h = h - HEADER_H - 2.0 * BODY_PAD;
            if count > 0 {
                assert!(body_h >= want_rows as f32 * TILE_H, "count={count} body_h={body_h} must fit {want_rows} rows");
            }
        }
        // 4 items -> compact 2x2 without wasted empty cells.
        assert_eq!(expanded_folder_size(4), (224.0, 250.0));
    }

    #[test]
    fn smart_expanded_folder_rect_anchors_away_from_neighbors() {
        let work = rect(0.0, 0.0, 1920.0, 1032.0);
        let items: Vec<DesktopItem> = (0..4).map(|i| DesktopItem::App { id: format!("app.{i}") }).collect();

        // Neighbor on the left (like Khung 1 left of Khung 2) -> expands right with zero overlap.
        let left_box = rect(100.0, 200.0, FOLDER_W, FOLDER_H);
        let right_folder = DesktopBox { id: 2, x: 260.0, y: 200.0, mode: BoxMode::Folder, items: items.clone(), ..Default::default() };
        let expanded = smart_expanded_folder_rect(&right_folder, &[left_box], work);
        assert_eq!((expanded.w, expanded.h), expanded_folder_size(4));
        assert_eq!(rect_overlap_area(expanded, left_box), 0.0, "must not overlap left neighbor");
        assert!(expanded.x >= left_box.right() + FOLDER_GAP, "keeps breathing gap from left neighbor: {expanded:?}");

        // Neighbor on the right -> expands left with zero overlap.
        let right_box = rect(460.0, 200.0, FOLDER_W, FOLDER_H);
        let left_folder = DesktopBox { id: 1, x: 300.0, y: 200.0, mode: BoxMode::Folder, items: items.clone(), ..Default::default() };
        let expanded_left = smart_expanded_folder_rect(&left_folder, &[right_box], work);
        assert_eq!(rect_overlap_area(expanded_left, right_box), 0.0, "must not overlap right neighbor");
        assert!(expanded_left.right() <= right_box.x - FOLDER_GAP, "keeps breathing gap from right neighbor: {expanded_left:?}");

        // Isolated folder -> stays centered on its tile.
        let centered = smart_expanded_folder_rect(&right_folder, &[], work);
        let anchor = folder_rect(&right_folder, work);
        assert!((centered.cx() - anchor.cx()).abs() <= 1.0 && (centered.cy() - anchor.cy()).abs() <= 1.0);
    }

    #[test]
    fn desktop_cfg_defaults_buddy_sound_to_true_for_legacy_toml() {
        let cfg: DesktopCfg = toml::from_str("enabled = true\n").expect("legacy desktop config parses");
        assert!(cfg.enabled);
        assert!(cfg.buddy_sound);

        let muted: DesktopCfg = toml::from_str("buddy_sound = false\n").expect("muted config parses");
        assert!(!muted.buddy_sound);
    }
}
