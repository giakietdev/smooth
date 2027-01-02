//! Per-monitor desktop-layer composition host for Desktop Glass Folders.
//! Always non-topmost and non-activating (`SmoothDesktop`), synchronized directly above `desktop_host`.
use crate::state::{State, What};
use crate::surface::{px, Cx, Place, Poke, Surface};
use crate::ui::{Ctx, Spot};
use crate::views;
use crate::win;
use smooth_compose::glass::fade;
use smooth_compose::parts::Lens;
use smooth_compose::play::Held;
use smooth_compose::toy3d::{BuddyRig, CardSheen, Reaction, SparkleAtlas, SparkleBurst};
use smooth_compose::{Backdrop, Bitmap, Gfx, GlassStyle, Layer};
use smooth_core::config::Edge;
use smooth_core::desktop::{
    clamp_box, expanded_folder_rect, folder_rect, grid_cols, normalize_buddy, rect_edge_distance, rect_overlap_area, slot_at, smart_expanded_folder_rect, BoxMode, DesktopBox, BODY_PAD, HEADER_H,
    MIN_W, TILE_W,
};
use smooth_core::{rect, Rect};
use smooth_motion::Motion;
use smooth_platform::util::Monitor;
use smooth_platform::wins::DeskZOrder;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows_numerics::Vector2;

/// Bottom-right resize handle hit area in DIP.
pub const RESIZE_GRIP: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeskZone {
    Spot(Place),
    Buddy,
    Header,
    ResizeSe,
    Body,
}

/// Compute the displayed monitor-relative DIP rect for a desktop box according to its mode and fold state.
pub fn box_display_rect(b: &DesktopBox, work: Rect, open_folder: Option<u32>) -> Rect {
    match b.mode {
        BoxMode::Fence => clamp_box(b.rect(), work, b.collapsed),
        BoxMode::Folder => {
            if open_folder == Some(b.id) {
                expanded_folder_rect(b, work)
            } else {
                folder_rect(b, work)
            }
        }
    }
}

struct ToyVisuals {
    /// `(normalized_key, bitmap, dip_size, rig)` so sticker/size changes update cleanly without leaks.
    buddy: Option<(String, Rc<Bitmap>, f32, BuddyRig)>,
    sheen: Option<CardSheen>,
    was_open_folder: bool,
}

/// Cached expanded folder bounds locked while open so dragging/hovering never causes layout jitter.
#[derive(Clone, Copy, Debug, PartialEq)]
struct OpenFolderLayout {
    id: u32,
    items: usize,
    anchor_pos: (f32, f32),
    work: Rect,
    rect: Rect,
}

/// Local Focus opacity for a box when a folder is open on the same monitor.
///
/// Overlapped siblings dim strongly (`0.22`), nearby boxes within `120 DIP` soften (`0.62`),
/// distant boxes stay vivid (`1.0`), and dragging an icon or High Contrast restores `1.0`.
fn local_focus_opacity(box_id: u32, box_rect: Rect, open: Option<(u32, Rect)>, dragging: bool, high_contrast: bool) -> f32 {
    if high_contrast || dragging {
        return 1.0;
    }
    let Some((open_id, open_rect)) = open else { return 1.0 };
    if box_id == open_id {
        return 1.0;
    }
    if rect_overlap_area(open_rect, box_rect) > 0.0 {
        0.22
    } else if rect_edge_distance(open_rect, box_rect) <= 120.0 {
        0.62
    } else {
        1.0
    }
}

pub struct DeskLayer {
    pub m: Monitor,
    pub key: String,
    pub scale: f32,
    pub ctx: Ctx,
    pub show: isize,
    pub input: isize,
    pub input_bounds: (i32, i32, i32, i32),
    gfx: Rc<Gfx>,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    boxes_root: ContainerVisual,
    style: GlassStyle,
    wall: Option<Layer>,
    lens: Lens,
    pub boxes: HashMap<u32, Surface>,
    /// Per-box wrapper visual under `boxes_root` owning Local Focus opacity without conflicting with `Glass::root`.
    focus_roots: HashMap<u32, ContainerVisual>,
    focus_opacity: HashMap<u32, f32>,
    open_layout: Option<OpenFolderLayout>,
    focus_open: Option<(u32, Rect)>,
    focus_high_contrast: bool,
    focus_reduced: bool,
    toys: HashMap<u32, ToyVisuals>,
    atlas: Option<SparkleAtlas>,
    bursts: Vec<SparkleBurst>,
    order: Vec<u32>,
    region: Vec<(i32, i32, i32, i32, i32)>,
    held: Option<Held>,
    shown: bool,
}

/// Order visible monitor box IDs from bottom-most to top-most (last = highest Z-order & hit priority).
///
/// The currently expanded folder (`open_folder`) or actively dragged/resized box (`active_box`)
/// is raised to the top. When both exist on the same monitor and differ, `active_box` sits on top.
fn ordered_box_ids(base_ids: &[u32], open_folder: Option<u32>, active_box: Option<u32>) -> Vec<u32> {
    let mut order = base_ids.to_vec();
    for top in [open_folder, active_box].into_iter().flatten() {
        if let Some(pos) = order.iter().position(|&id| id == top) {
            let id = order.remove(pos);
            order.push(id);
        }
    }
    order
}

/// Synchronize `kids` (children of `boxes_root`) to match `desired` bottom-to-top with minimal
/// WinRT mutations so animations continue without flicker and already-parented visuals never hit
/// `E_INVALIDARG`.
fn sync_visual_order<'a>(kids: &VisualCollection, visual_of: impl Fn(u32) -> Option<&'a ContainerVisual>, current: &[u32], desired: &[u32]) -> Result<Vec<u32>> {
    let want: Vec<u32> = desired.iter().copied().filter(|&id| visual_of(id).is_some()).collect();
    if current == want.as_slice() {
        return Ok(want);
    }

    // Fast path 1: one box raised to the very top (opening a folder or starting a drag/resize).
    if current.len() == want.len() {
        if let Some(&top) = want.last() {
            if let Some(pos) = current.iter().position(|&id| id == top) {
                let rest_matches = current.iter().enumerate().filter(|&(i, _)| i != pos).map(|(_, &id)| id).eq(want[..want.len() - 1].iter().copied());
                if rest_matches {
                    if let Some(v) = visual_of(top) {
                        let _ = kids.Remove(v);
                        kids.InsertAtTop(v)?;
                        return Ok(want);
                    }
                }
            }
        }
        // Fast path 2: former top box returning to the very bottom (closing the first folder).
        if let Some(&bottom) = want.first() {
            if current.last() == Some(&bottom) && current[..current.len() - 1] == want[1..] {
                if let Some(v) = visual_of(bottom) {
                    let _ = kids.Remove(v);
                    kids.InsertAtBottom(v)?;
                    return Ok(want);
                }
            }
        }
    }

    // General path: keep any already-ordered bottom prefix untouched and re-append only the suffix.
    let prefix = current.iter().zip(want.iter()).take_while(|(a, b)| a == b).count();
    for &id in &want[prefix..] {
        if let Some(v) = visual_of(id) {
            let _ = kids.Remove(v);
            kids.InsertAtTop(v)?;
        }
    }
    Ok(want)
}

fn drop_slot_in_body(lx: f32, ly: f32, rect_w: f32, scroll: f32, count: usize, rtl: bool) -> usize {
    let body_w = (rect_w - 2.0 * BODY_PAD).max(1.0);
    let cols = grid_cols(body_w);
    let cell_w = body_w / cols as f32;
    let rel_x_raw = if rtl { (rect_w - BODY_PAD - lx).max(0.0) } else { (lx - BODY_PAD).max(0.0) };
    let rel_x = rel_x_raw * (TILE_W / cell_w);
    let rel_y = (ly - HEADER_H - BODY_PAD).max(0.0) + scroll;
    slot_at(rel_x, rel_y, cols, count)
}

impl DeskLayer {
    pub fn new(gfx: &Rc<Gfx>, st: &State, m: &Monitor, key: String) -> Result<DeskLayer> {
        let (show, input) = win::desktop_pair(m.x, m.y, m.w, m.h)?;
        Self::inside(gfx, st, m, key, show, input).inspect_err(|_| {
            win::destroy(input);
            win::destroy(show);
        })
    }

    fn inside(gfx: &Rc<Gfx>, st: &State, m: &Monitor, key: String, show: isize, input: isize) -> Result<DeskLayer> {
        let scale = m.scale * st.cfg.general.size / 100.0;
        let c = &gfx.compositor;
        let target = unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(smooth_platform::util::hwnd(show), false)? };
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let boxes_root = c.CreateContainerVisual()?;
        boxes_root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        root.Children()?.InsertAtTop(&boxes_root)?;
        target.SetRoot(&root)?;
        Ok(DeskLayer {
            ctx: Ctx { apps: 0, monitor: m.id, w: m.w as f32 / scale, h: m.h as f32 / scale },
            m: m.clone(),
            key,
            scale,
            show,
            input,
            input_bounds: (0, 0, 1, 1),
            gfx: gfx.clone(),
            _target: target,
            root,
            boxes_root,
            style: GlassStyle::new(gfx, Backdrop::Solid, scale, Self::shadow(st), (0.0, 1.0))?,
            wall: None,
            lens: Lens::new(gfx)?,
            boxes: HashMap::new(),
            focus_roots: HashMap::new(),
            focus_opacity: HashMap::new(),
            open_layout: None,
            focus_open: None,
            focus_high_contrast: false,
            focus_reduced: false,
            toys: HashMap::new(),
            atlas: None,
            bursts: vec![],
            order: vec![],
            region: vec![],
            held: None,
            shown: false,
        })
    }

    fn shadow(st: &State) -> (f32, f32) {
        (if st.pal.edge.is_some() { 0.0 } else { st.cfg.look.shadows / 100.0 } * if st.pal.dark { 1.0 } else { 0.55 }, st.cfg.look.corners / 100.0)
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    pub fn desktop_point(&self, sx: i32, sy: i32) -> (f32, f32) {
        ((sx - self.m.x) as f32 / self.scale, (sy - self.m.y) as f32 / self.scale)
    }

    /// Usable desktop area in monitor-relative DIP, excluding Smooth's bar strip when present on this monitor.
    pub fn work_rect(&self, st: &State) -> Rect {
        let mut r = rect(0.0, 0.0, self.ctx.w, self.ctx.h);
        if st.bars.contains(&self.m.id) {
            let strip = crate::layout::strip(st);
            match st.cfg.bar.edge {
                Edge::Bottom => r.h = (r.h - strip).max(HEADER_H),
                Edge::Top => {
                    r.y += strip;
                    r.h = (r.h - strip).max(HEADER_H);
                }
                Edge::Left => {
                    r.x += strip;
                    r.w = (r.w - strip).max(MIN_W);
                }
                Edge::Right => r.w = (r.w - strip).max(MIN_W),
            }
        }
        r
    }

    pub fn restyle(&mut self, st: &State, motion: Motion, solid: bool, wall: Option<&Rc<Bitmap>>) -> Result<()> {
        let backdrop = match wall {
            _ if solid => Backdrop::Solid,
            Some(b) => {
                let l = self.gfx.layer()?;
                l.paint(b.w as f32, b.h as f32, 1.0, |p| p.image(b, p.area(), 0.0, 1.0))?;
                l.stretch()?;
                let brush = l.brush().cast()?;
                self.wall = Some(l);
                Backdrop::Wallpaper(brush)
            }
            None => Backdrop::Live,
        };
        self.style = GlassStyle::new(&self.gfx, backdrop, self.scale, Self::shadow(st), (0.0, 1.0))?;
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let mut done = Ok(());
        for s in self.boxes.values_mut() {
            done = done.and(s.redo(&cx, &self.style));
        }
        self.atlas = None;
        self.bursts.clear();
        let want_sheen = desk_toys_allowed(st.pal.edge.is_some(), st.saving());
        let want_shadow = buddy_shadow_enabled(st.saving(), st.cfg.look.shadows);
        for toy in self.toys.values_mut() {
            if !want_sheen {
                toy.sheen = None;
            } else if let Some(sheen) = &toy.sheen {
                let _ = sheen.settle();
            }
            if let Some((_, _, _, rig)) = &mut toy.buddy {
                let _ = rig.set_shadow(want_shadow);
            }
        }
        done
    }

    /// Update only desktop box glass tint & rim brushes live when `desktop.opacity` changes.
    pub fn restyle_opacity(&mut self, st: &State) -> Result<()> {
        let pal = crate::surface::desk_palette(&st.pal, st.cfg.desktop.opacity);
        let mut done = Ok(());
        for s in self.boxes.values_mut() {
            done = done.and(s.glass.style(&self.style, &pal));
        }
        done
    }

    pub fn settle(&self) {
        for s in self.boxes.values() {
            let _ = s.glass.settle();
            let _ = s.page.settle(self.scale);
        }
        for (id, wrapper) in &self.focus_roots {
            if let Some(&op) = self.focus_opacity.get(id) {
                let _ = fade(wrapper, None, op, Duration::ZERO, Duration::ZERO);
            }
        }
        for toy in self.toys.values() {
            if let Some((_, _, _, rig)) = &toy.buddy {
                let _ = rig.settle();
            }
            if let Some(sheen) = &toy.sheen {
                let _ = sheen.settle();
            }
        }
    }

    pub fn recover(&mut self, st: &State, motion: Motion, solid: bool, wall: Option<&Rc<Bitmap>>) -> Result<()> {
        self.toys.clear();
        self.atlas = None;
        self.bursts.clear();
        let r = self.restyle(st, motion, solid, wall);
        self.settle();
        r
    }

    /// Sync surfaces for boxes belonging to this monitor. Returns `true` when the layer just became visible.
    pub fn refresh(&mut self, st: &State, motion: Motion, dirty: u32, active_box: Option<u32>) -> Result<bool> {
        let active: Vec<&smooth_core::desktop::DesktopBox> =
            if st.cfg.desktop.enabled && !st.cfg.desktop.hidden { st.cfg.desktop.boxes.iter().filter(|b| b.monitor == self.key || (self.m.primary && b.monitor.is_empty())).collect() } else { vec![] };

        let want_ids: Vec<u32> = active.iter().map(|b| b.id).collect();
        let kids = self.boxes_root.Children()?;
        self.boxes.retain(|id, _| want_ids.contains(id));
        self.focus_roots.retain(|id, wrapper| {
            let keep = want_ids.contains(id);
            if !keep {
                let _ = wrapper.Children().and_then(|c| c.RemoveAll());
                let _ = kids.Remove(&*wrapper);
            }
            keep
        });
        self.focus_opacity.retain(|id, _| want_ids.contains(id));
        self.toys.retain(|id, _| want_ids.contains(id));
        self.order.retain(|id| self.boxes.contains_key(id));

        let work = self.work_rect(st);
        let open_folder_box = st.desk_open_folder.and_then(|oid| active.iter().copied().find(|b| b.id == oid && b.mode == BoxMode::Folder));
        let open_rect = if let Some(b) = open_folder_box {
            let anchor_pos = (b.x, b.y);
            let cached = self.open_layout.filter(|l| l.id == b.id && l.items == b.items.len() && l.anchor_pos == anchor_pos && l.work == work).map(|l| l.rect);
            let r = cached.unwrap_or_else(|| {
                let others: Vec<Rect> = active.iter().filter(|o| o.id != b.id).map(|o| box_display_rect(o, work, None)).collect();
                smart_expanded_folder_rect(b, &others, work)
            });
            self.open_layout = Some(OpenFolderLayout { id: b.id, items: b.items.len(), anchor_pos, work, rect: r });
            Some((b.id, r))
        } else {
            self.open_layout = None;
            None
        };

        let size = (self.m.w as f32, self.m.h as f32);
        let mut failed = Ok(());
        {
            let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
            for b in &active {
                let is_open_folder = open_rect.is_some_and(|(oid, _)| oid == b.id);
                let r = if is_open_folder { open_rect.unwrap().1 } else { box_display_rect(b, work, None) };
                let what = What::DesktopBox(b.id);
                if let Some(s) = self.boxes.get_mut(&b.id) {
                    let was_open = self.toys.get(&b.id).is_some_and(|t| t.was_open_folder);
                    let spring = if active_box == Some(b.id) {
                        None
                    } else if !was_open && is_open_folder {
                        motion.panel()
                    } else if was_open && !is_open_folder {
                        motion.retreat()
                    } else {
                        motion.follow()
                    };
                    if !was_open && is_open_folder {
                        let _ = s.glass.lift((0.0, 0.0), None);
                        let _ = s.glass.press(false, None);
                    }
                    if let Err(e) = s.update(&cx, &what, r, dirty, spring) {
                        if failed.is_ok() {
                            failed = Err(e);
                        }
                    }
                } else {
                    match Surface::new(&cx, &self.style, size, &what, r, (0.5, 0.0)) {
                        Ok(s) => {
                            let res = self.gfx.compositor.CreateContainerVisual().and_then(|wrapper| {
                                wrapper.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
                                wrapper.Children()?.InsertAtTop(&s.glass.root)?;
                                kids.InsertAtTop(&wrapper)?;
                                s.glass.show()?;
                                Ok(wrapper)
                            });
                            match res {
                                Ok(wrapper) => {
                                    self.focus_roots.insert(b.id, wrapper);
                                    self.focus_opacity.insert(b.id, 1.0);
                                    self.boxes.insert(b.id, s);
                                    self.order.push(b.id);
                                }
                                Err(e) => {
                                    if failed.is_ok() {
                                        failed = Err(e);
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            if failed.is_ok() {
                                failed = Err(e);
                            }
                        }
                    }
                }
            }
        }
        let want_order = ordered_box_ids(&want_ids, st.desk_open_folder, active_box);
        match sync_visual_order(&kids, |id| self.focus_roots.get(&id), &self.order, &want_order) {
            Ok(synced) => self.order = synced,
            Err(e) => {
                if failed.is_ok() {
                    failed = Err(e);
                }
            }
        }
        self.focus_open = open_rect;
        self.focus_high_contrast = st.pal.edge.is_some();
        self.focus_reduced = motion.reduced;
        let dragging = self.held.is_some() || st.desk_drop.is_some();
        self.apply_focus_opacity(dragging, false);
        for b in &active {
            let is_open_folder = b.mode == BoxMode::Folder && st.desk_open_folder == Some(b.id);
            self.sync_toy(b, st, is_open_folder);
        }

        let was_shown = self.shown;
        self.mask(st);
        failed.map(|()| !was_shown && self.shown)
    }

    fn apply_focus_opacity(&mut self, dragging: bool, fast_restore: bool) {
        let ids: Vec<u32> = self.order.clone();
        for id in ids {
            let (Some(s), Some(wrapper)) = (self.boxes.get(&id), self.focus_roots.get(&id)) else { continue };
            let target = local_focus_opacity(id, s.rect, self.focus_open, dragging, self.focus_high_contrast);
            let prev = self.focus_opacity.get(&id).copied().unwrap_or(1.0);
            if (prev - target).abs() <= 0.005 {
                continue;
            }
            let dur = if self.focus_reduced {
                Duration::ZERO
            } else if target < prev {
                Duration::from_millis(140)
            } else if fast_restore {
                Duration::from_millis(75)
            } else {
                Duration::from_millis(160)
            };
            if fade(wrapper, None, target, dur, Duration::ZERO).is_ok() {
                self.focus_opacity.insert(id, target);
            }
        }
    }

    fn sync_toy(&mut self, b: &DesktopBox, st: &State, is_open_folder: bool) {
        let Some(s) = self.boxes.get(&b.id) else { return };
        let toy = self.toys.entry(b.id).or_insert_with(|| ToyVisuals { buddy: None, sheen: None, was_open_folder: is_open_folder });
        toy.was_open_folder = is_open_folder;

        if !desk_toys_allowed(st.pal.edge.is_some(), st.saving()) {
            toy.sheen = None;
        } else if toy.sheen.is_none() {
            toy.sheen = CardSheen::new(&self.gfx, &s.glass).ok();
        }
        let want_shadow = buddy_shadow_enabled(st.saving(), st.cfg.look.shadows);

        let compact_folder = b.mode == BoxMode::Folder && !is_open_folder;
        let (dip_size, anchor_x, overhang_dip) = if compact_folder { (52.0, 0.5, 45.0) } else { (54.0, 0.5, 48.0) };
        let min_y_px = (2.0 * self.scale).round();
        let buddy_visible = !(b.mode == BoxMode::Fence && b.collapsed);
        let key = normalize_buddy(&b.buddy);
        let resolved = crate::buddies::resolve(&key, &st.desk_buddy_cache);

        match resolved {
            Some(bmp) => {
                let reuse = toy.buddy.as_ref().is_some_and(|(old_key, old_bmp, _, _)| *old_key == key && Rc::ptr_eq(old_bmp, &bmp));
                if reuse {
                    if let Some((_, _, old_dip, rig)) = &mut toy.buddy {
                        if (*old_dip - dip_size).abs() > f32::EPSILON && rig.set_bitmap(&bmp, dip_size, self.scale).is_ok() {
                            *old_dip = dip_size;
                        }
                        let _ = rig.set_placement(anchor_x, overhang_dip, min_y_px, self.scale);
                        let _ = rig.set_shadow(want_shadow);
                        let _ = rig.set_visible(buddy_visible);
                    }
                } else {
                    toy.buddy = BuddyRig::new(&self.gfx, &s.glass, &bmp, dip_size, self.scale, anchor_x, overhang_dip, min_y_px).ok().map(|mut rig| {
                        let _ = rig.set_shadow(want_shadow);
                        let _ = rig.set_visible(buddy_visible);
                        (key, bmp, dip_size, rig)
                    });
                }
            }
            None => {
                toy.buddy = None;
            }
        }
    }

    fn buddy_hit_rect(&self, st: &State, box_id: u32) -> Option<Rect> {
        let b = st.cfg.desktop.boxes.iter().find(|b| b.id == box_id)?;
        if b.mode == BoxMode::Fence && b.collapsed {
            return None;
        }
        let s = self.boxes.get(&box_id)?;
        let (_, _, _, rig) = self.toys.get(&box_id)?.buddy.as_ref()?;
        Some(rig.hit_rect_dip(s.rect))
    }

    /// Update `desk_input` window region so only visible boxes (and peeking buddies) accept mouse input and the rest is click-through.
    fn mask(&mut self, st: &State) {
        let k = self.scale;
        let mut v = Vec::with_capacity(self.order.len() * 2);
        for id in &self.order {
            if let Some(s) = self.boxes.get(id) {
                let r = px(s.rect, k);
                let radius = (views::radius(st, &s.what, (s.rect.w, s.rect.h)) * k) as i32;
                v.push((r.x as i32, r.y as i32, r.right() as i32, r.bottom() as i32, radius));
                if let Some(br) = self.buddy_hit_rect(st, *id) {
                    let bp = px(br, k);
                    let brad = (br.w.min(br.h) * 0.25 * k) as i32;
                    v.push((bp.x as i32, bp.y as i32, bp.right() as i32, bp.bottom() as i32, brad));
                }
            }
        }
        if v.is_empty() {
            if self.shown {
                win::visible(self.input, false);
                win::visible(self.show, false);
                self.shown = false;
            }
            if !self.region.is_empty() {
                win::region(self.input, (self.input_bounds.0, self.input_bounds.1), &[]);
                self.region.clear();
            }
            return;
        }
        if v != self.region {
            let bounds = smooth_core::layout::input_bounds(&v, self.m.w, self.m.h);
            if bounds != self.input_bounds {
                win::place(self.input, self.m.x + bounds.0, self.m.y + bounds.1, bounds.2, bounds.3);
                self.input_bounds = bounds;
            }
            win::region(self.input, (bounds.0, bounds.1), &v);
            self.region = v;
        }
        if !self.shown {
            win::visible(self.show, true);
            win::visible(self.input, true);
            self.shown = true;
        }
    }

    pub fn sync_zorder(&self, anchor: DeskZOrder) -> bool {
        if self.shown {
            win::place_desktop_zorder(self.show, self.input, anchor)
        } else {
            true
        }
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<(u32, Option<Place>)> {
        for id in self.order.iter().rev() {
            let Some(s) = self.boxes.get(id) else { continue };
            if let Some((lx, ly)) = s.local(x, y) {
                return Some((*id, s.page.hit(lx, ly)));
            }
        }
        None
    }

    pub fn hit_zone(&self, st: &State, x: f32, y: f32) -> Option<(u32, DeskZone)> {
        for id in self.order.iter().rev() {
            let Some(s) = self.boxes.get(id) else { continue };
            if let Some((lx, ly)) = s.local(x, y) {
                let b = st.cfg.desktop.boxes.iter().find(|b| b.id == *id);
                let is_folder = b.is_some_and(|b| b.mode == BoxMode::Folder);
                let collapsed = b.is_some_and(|b| b.mode == BoxMode::Fence && b.collapsed);
                if !st.cfg.desktop.locked && !collapsed && !is_folder && lx >= s.rect.w - RESIZE_GRIP && ly >= s.rect.h - RESIZE_GRIP {
                    return Some((*id, DeskZone::ResizeSe));
                }
                if let Some(place) = s.page.hit(lx, ly) {
                    return Some((*id, DeskZone::Spot(place)));
                }
                if self.buddy_hit_rect(st, *id).is_some_and(|br| br.contains(x, y)) {
                    return Some((*id, DeskZone::Buddy));
                }
                if ly < HEADER_H {
                    return Some((*id, DeskZone::Header));
                }
                return Some((*id, DeskZone::Body));
            }
            if self.buddy_hit_rect(st, *id).is_some_and(|br| br.contains(x, y)) {
                return Some((*id, DeskZone::Buddy));
            }
        }
        None
    }

    /// Pure GPU hover update for a box's 3D buddy tilt and holographic card sheen (zero D2D repaints).
    pub fn hover_toy(&self, st: &State, box_id: u32, pt_dip: (f32, f32), motion: Motion) {
        let (Some(s), Some(toy)) = (self.boxes.get(&box_id), self.toys.get(&box_id)) else { return };
        let lx = pt_dip.0 - s.rect.x;
        let ly = pt_dip.1 - s.rect.y;
        if let Some((_, _, _, rig)) = &toy.buddy {
            let nx = ((lx / s.rect.w.max(1.0)) * 2.0 - 1.0).clamp(-1.0, 1.0);
            let ny = ((ly / s.rect.h.max(1.0)) * 2.0 - 1.0).clamp(-1.0, 1.0);
            let _ = rig.hover(nx, ny, motion);
        }
        if let Some(sheen) = &toy.sheen {
            if st.pal.edge.is_none() && s.rect.contains(pt_dip.0, pt_dip.1) {
                let b = st.cfg.desktop.boxes.iter().find(|b| b.id == box_id);
                let accent = b.map_or(st.pal.accent, |b| views::desktop::box_accent(st, &b.color));
                let radius_px = (s.rect.w.max(s.rect.h) * 0.42).clamp(80.0, 180.0) * self.scale;
                let _ = sheen.move_to((lx * self.scale, ly * self.scale), radius_px, accent, st.pal.dark, motion);
            } else {
                let _ = sheen.hide(motion);
            }
        }
    }

    pub fn leave_toy(&self, box_id: u32, motion: Motion) {
        let Some(toy) = self.toys.get(&box_id) else { return };
        if let Some((_, _, _, rig)) = &toy.buddy {
            let _ = rig.leave(motion);
        }
        if let Some(sheen) = &toy.sheen {
            let _ = sheen.hide(motion);
        }
    }

    pub fn lean_toy(&self, box_id: u32, deg: f32, motion: Motion) {
        if let Some((_, _, _, rig)) = self.toys.get(&box_id).and_then(|t| t.buddy.as_ref()) {
            let _ = rig.lean(deg, motion);
        }
    }

    /// Subtle GPU lift on hover for compact 2×2 folder tiles (always clears cleanly when `on == false`).
    pub fn hover_folder(&self, st: &State, box_id: u32, on: bool, motion: Motion) {
        let Some(s) = self.boxes.get(&box_id) else { return };
        if !on {
            let _ = s.glass.lift((0.0, 0.0), motion.follow());
            return;
        }
        if motion.reduced {
            return;
        }
        let compact = st.cfg.desktop.boxes.iter().any(|b| b.id == box_id && b.mode == BoxMode::Folder && st.desk_open_folder != Some(box_id));
        if compact {
            let _ = s.glass.lift((0.0, -3.5 * self.scale), motion.bounce());
        }
    }

    /// Tactile squeeze on press for compact 2×2 folder tiles.
    pub fn press_folder(&self, st: &State, box_id: u32, down: bool, motion: Motion) {
        let Some(s) = self.boxes.get(&box_id) else { return };
        if !down {
            let _ = s.glass.press(false, motion.bounce());
            return;
        }
        if motion.reduced {
            return;
        }
        let compact = st.cfg.desktop.boxes.iter().any(|b| b.id == box_id && b.mode == BoxMode::Folder && st.desk_open_folder != Some(box_id));
        if compact {
            let _ = s.glass.press(true, motion.feedback());
        }
    }

    /// Play a tactile press/bounce/hop animation on one app tile inside a desktop box.
    pub fn poke_tile(&mut self, st: &State, box_id: u32, key: &str, poke: Poke, motion: Motion) {
        let _ = self.with(st, motion, box_id, |cx, s| s.page.poke_tile(cx, key, poke));
    }

    pub fn celebrate(&mut self, st: &State, box_id: u32, origin_dip: Option<(f32, f32)>, kind: Reaction, motion: Motion) {
        let Some(s) = self.boxes.get(&box_id) else { return };
        let b = st.cfg.desktop.boxes.iter().find(|b| b.id == box_id);
        let buddy_visible = b.is_some_and(|b| !(b.mode == BoxMode::Fence && b.collapsed));
        if buddy_visible {
            if let Some((_, _, _, rig)) = self.toys.get(&box_id).and_then(|t| t.buddy.as_ref()) {
                let _ = rig.celebrate(kind, motion);
            }
        }
        if !desk_toys_allowed(st.pal.edge.is_some(), st.saving()) || motion.reduced {
            return;
        }
        if self.atlas.as_ref().is_none_or(|a| a.generation() != self.gfx.generation()) {
            self.atlas = SparkleAtlas::new(&self.gfx, self.scale).ok();
        }
        let Some(atlas) = &self.atlas else { return };
        let (ox, oy) = origin_dip.unwrap_or((s.rect.cx(), s.rect.y + 12.0));
        let accent = b.map_or(st.pal.accent, |b| views::desktop::box_accent(st, &b.color));
        if let Ok(Some(burst)) = SparkleBurst::spawn(&self.gfx, &self.root, atlas, (ox * self.scale, oy * self.scale), accent, self.scale, motion) {
            self.bursts.push(burst);
        }
    }

    pub fn box_rect(&self, box_id: u32) -> Option<Rect> {
        self.boxes.get(&box_id).map(|s| s.rect)
    }

    /// Compute the desktop box and grid insertion slot under monitor-relative DIP `(x, y)`.
    pub fn drop_slot(&self, st: &State, x: f32, y: f32) -> Option<(u32, Option<usize>)> {
        for id in self.order.iter().rev() {
            let Some(s) = self.boxes.get(id) else { continue };
            let Some((lx, ly)) = s.local(x, y) else { continue };
            let Some(b) = st.cfg.desktop.boxes.iter().find(|b| b.id == *id) else { continue };
            let compact_folder = b.mode == BoxMode::Folder && st.desk_open_folder != Some(*id);
            if compact_folder || (b.mode == BoxMode::Fence && b.collapsed) {
                return Some((*id, Some(b.items.len())));
            }
            return Some((*id, Some(drop_slot_in_body(lx, ly, s.rect.w, s.page.body_scroll(), b.items.len(), st.rtl))));
        }
        None
    }

    /// Show a floating icon under the desktop pointer while dragging an item between slots or boxes.
    pub fn hold(&mut self, motion: Motion, b: &Bitmap, size: (f32, f32), at: (i32, i32)) -> Result<()> {
        if !self.shown {
            return Ok(());
        }
        let k = self.scale;
        let (x, y, pad) = (at.0 - self.m.x, at.1 - self.m.y, (size.0.max(size.1) * k) as i32 + 40);
        let inside = x > -pad && x < self.m.w + pad && y > -pad && y < self.m.h + pad;
        if !inside {
            self.let_go();
            return Ok(());
        }
        if self.held.is_none() {
            let (w, h) = ((size.0 * k).round(), (size.1 * k).round());
            let v = Held::new(&self.gfx, b, (w, h), (w / 2.0, h * 0.5), k, motion.follow())?;
            self.root.Children()?.InsertAtTop(&v.root)?;
            self.held = Some(v);
            self.focus_reduced = motion.reduced;
            self.apply_focus_opacity(true, true);
        }
        if let Some(v) = &self.held {
            v.at(x as f32, y as f32)?;
        }
        Ok(())
    }

    pub fn let_go(&mut self) {
        if let Some(v) = self.held.take() {
            let _ = self.root.Children().and_then(|c| c.Remove(&v.root));
            self.apply_focus_opacity(false, false);
        }
    }

    pub fn spot(&self, box_id: u32, p: Place) -> Option<(&Spot, Rect)> {
        let s = self.boxes.get(&box_id)?;
        Some((s.page.spot(p)?, s.page.place(p)?.offset(s.rect.x, s.rect.y)))
    }

    pub fn with<R>(&mut self, st: &State, motion: Motion, box_id: u32, f: impl FnOnce(&Cx, &mut Surface) -> R) -> Option<R> {
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let s = self.boxes.get_mut(&box_id)?;
        Some(f(&cx, s))
    }

    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        self.bursts.retain(|b| b.until() > now);
        let mut next: Option<Instant> = self.bursts.iter().map(SparkleBurst::until).min();
        for s in self.boxes.values_mut() {
            if let Some(t) = s.tick(now) {
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        }
        next
    }
}

impl Drop for DeskLayer {
    fn drop(&mut self) {
        // Detach and release WinRT compositor visuals/animations before disconnecting the desktop target and HWNDs.
        self.focus_open = None;
        self.bursts.clear();
        if let Some(v) = self.held.take() {
            let _ = self.root.Children().and_then(|c| c.Remove(&v.root));
        }
        self.toys.clear();
        self.atlas = None;
        for wrapper in self.focus_roots.values() {
            let _ = wrapper.Children().and_then(|c| c.RemoveAll());
        }
        self.focus_roots.clear();
        self.focus_opacity.clear();
        self.boxes.clear();
        self.wall = None;
        let _ = self.boxes_root.Children().and_then(|c| c.RemoveAll());
        let _ = self.root.Children().and_then(|c| c.RemoveAll());
        let _ = self._target.SetRoot(None);
        crate::drop::refuse(self.input);
        win::destroy(self.input);
        win::destroy(self.show);
    }
}

/// Whether expensive desktop card toys (`CardSheen`, `SparkleBurst`) should stay enabled.
fn desk_toys_allowed(high_contrast: bool, saving: bool) -> bool {
    !high_contrast && !saving
}

/// Whether the peeking buddy's WinRT `DropShadow` blur pass should stay enabled.
fn buddy_shadow_enabled(saving: bool, shadows: f32) -> bool {
    !saving && shadows > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::desktop::{FOLDER_H, FOLDER_W};

    #[test]
    fn saving_mode_disables_desktop_toys_and_buddy_shadows() {
        assert!(desk_toys_allowed(false, false));
        assert!(!desk_toys_allowed(false, true));
        assert!(!desk_toys_allowed(true, false));

        assert!(buddy_shadow_enabled(false, 100.0));
        assert!(!buddy_shadow_enabled(true, 100.0));
        assert!(!buddy_shadow_enabled(false, 0.0));
    }

    #[test]
    fn box_display_rect_handles_fence_folded_and_expanded_folder() {
        let work = rect(0.0, 0.0, 1920.0, 1032.0);
        let fence = DesktopBox { id: 1, x: 100.0, y: 120.0, w: 320.0, h: 260.0, mode: BoxMode::Fence, ..Default::default() };
        assert_eq!(box_display_rect(&fence, work, None), rect(100.0, 120.0, 320.0, 260.0));

        let mut folder = DesktopBox { id: 2, x: 200.0, y: 200.0, w: 340.0, h: 280.0, collapsed: true, mode: BoxMode::Folder, ..Default::default() };
        assert_eq!(box_display_rect(&folder, work, None), rect(200.0, 200.0, FOLDER_W, FOLDER_H), "folder ignores collapsed flag");
        let expanded = box_display_rect(&folder, work, Some(2));
        assert_eq!((expanded.w, expanded.h), smooth_core::desktop::expanded_folder_size(0));
        assert!(expanded.x <= 200.0 && expanded.right() >= 200.0 + FOLDER_W);
        folder.collapsed = false;
        assert_eq!(box_display_rect(&folder, work, Some(99)), rect(200.0, 200.0, FOLDER_W, FOLDER_H));
    }

    #[test]
    fn local_focus_opacity_dims_by_distance_and_restores_on_drag_or_hc() {
        let open_r = rect(260.0, 200.0, 224.0, 250.0);
        let open = Some((2u32, open_r));
        let overlapped = rect(140.0, 200.0, 148.0, 164.0);
        let nearby = rect(100.0, 200.0, 148.0, 164.0); // 12 DIP gap <= 120 DIP
        let distant = rect(900.0, 200.0, 148.0, 164.0);

        assert_eq!(local_focus_opacity(2, open_r, open, false, false), 1.0);
        assert_eq!(local_focus_opacity(1, overlapped, open, false, false), 0.22);
        assert_eq!(local_focus_opacity(3, nearby, open, false, false), 0.62);
        assert_eq!(local_focus_opacity(4, distant, open, false, false), 1.0);
        // Dragging an icon or High Contrast restores full visibility immediately.
        assert_eq!(local_focus_opacity(1, overlapped, open, true, false), 1.0);
        assert_eq!(local_focus_opacity(1, overlapped, open, false, true), 1.0);
        assert_eq!(local_focus_opacity(1, overlapped, None, false, false), 1.0);
    }

    #[test]
    fn ordered_box_ids_raises_open_folder_and_active_box_to_top() {
        let base = [1, 2, 3];
        assert_eq!(ordered_box_ids(&base, None, None), vec![1, 2, 3]);
        assert_eq!(ordered_box_ids(&base, Some(1), None), vec![2, 3, 1]);
        assert_eq!(ordered_box_ids(&base, None, Some(1)), vec![2, 3, 1]);
        assert_eq!(ordered_box_ids(&base, Some(1), Some(1)), vec![2, 3, 1]);
        assert_eq!(ordered_box_ids(&base, Some(1), Some(2)), vec![3, 1, 2]);
        assert_eq!(ordered_box_ids(&base, Some(99), None), vec![1, 2, 3]);
    }

    #[test]
    fn sync_visual_order_reorders_boxes_under_overlay_siblings() {
        let easel = crate::ui::tests::Easel::new();
        let c = &easel.gfx.compositor;
        let root = c.CreateContainerVisual().unwrap();
        let boxes_root = c.CreateContainerVisual().unwrap();
        let held_overlay = c.CreateContainerVisual().unwrap();
        root.Children().unwrap().InsertAtTop(&boxes_root).unwrap();
        root.Children().unwrap().InsertAtTop(&held_overlay).unwrap();

        let mut map = HashMap::new();
        let kids = boxes_root.Children().unwrap();
        for id in [1u32, 2, 3] {
            let v = c.CreateContainerVisual().unwrap();
            kids.InsertAtTop(&v).unwrap();
            map.insert(id, v);
        }

        let child_ids = |collection: &VisualCollection, m: &HashMap<u32, ContainerVisual>| -> Vec<u32> {
            collection
                .into_iter()
                .map(|vis| {
                    let vis_raw = vis.as_raw();
                    *m.iter().find(|(_, cv)| cv.cast::<Visual>().unwrap().as_raw() == vis_raw).unwrap().0
                })
                .collect()
        };

        // Open folder 1 -> moves above 2 and 3.
        let mut order = vec![1, 2, 3];
        order = sync_visual_order(&kids, |id| map.get(&id), &order, &[2, 3, 1]).unwrap();
        assert_eq!(order, vec![2, 3, 1]);
        assert_eq!(child_ids(&kids, &map), vec![2, 3, 1]);

        // Close folder 1 -> restores bottom-to-top config order.
        order = sync_visual_order(&kids, |id| map.get(&id), &order, &[1, 2, 3]).unwrap();
        assert_eq!(order, vec![1, 2, 3]);
        assert_eq!(child_ids(&kids, &map), vec![1, 2, 3]);

        // Middle box 2 promoted while dragging -> [1, 3, 2], then restored -> [1, 2, 3].
        order = sync_visual_order(&kids, |id| map.get(&id), &order, &[1, 3, 2]).unwrap();
        assert_eq!(order, vec![1, 3, 2]);
        assert_eq!(child_ids(&kids, &map), vec![1, 3, 2]);
        order = sync_visual_order(&kids, |id| map.get(&id), &order, &[1, 2, 3]).unwrap();
        assert_eq!(order, vec![1, 2, 3]);
        assert_eq!(child_ids(&kids, &map), vec![1, 2, 3]);

        // Overlay sibling (`held` / `SparkleBurst`) must remain above `boxes_root` on `root`.
        let root_children: Vec<_> = root.Children().unwrap().into_iter().collect();
        assert_eq!(root_children.len(), 2);
        assert_eq!(root_children[0].as_raw(), boxes_root.cast::<Visual>().unwrap().as_raw());
        assert_eq!(root_children[1].as_raw(), held_overlay.cast::<Visual>().unwrap().as_raw());
    }

    #[test]
    fn drop_slot_in_body_mirrors_columns_in_rtl() {
        let w = 312.0; // body_w = 288 -> 3 cols of 96 DIP
        let y = HEADER_H + BODY_PAD + 10.0;
        // Near physical left edge -> col 0 in LTR, col 2 in RTL.
        assert_eq!(drop_slot_in_body(BODY_PAD + 10.0, y, w, 0.0, 6, false), 0);
        assert_eq!(drop_slot_in_body(BODY_PAD + 10.0, y, w, 0.0, 6, true), 2);
        // Near physical right edge -> col 2 in LTR, col 0 in RTL.
        assert_eq!(drop_slot_in_body(w - BODY_PAD - 10.0, y, w, 0.0, 6, false), 2);
        assert_eq!(drop_slot_in_body(w - BODY_PAD - 10.0, y, w, 0.0, 6, true), 0);
    }
}
