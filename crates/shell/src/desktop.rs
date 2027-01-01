//! Per-monitor desktop-layer composition host for Desktop Glass Folders.
//! Always non-topmost and non-activating (`SmoothDesktop`), synchronized directly above `desktop_host`.
use crate::state::{State, What};
use crate::surface::{px, Cx, Place, Surface};
use crate::ui::{Ctx, Spot};
use crate::views;
use crate::win;
use smooth_compose::parts::Lens;
use smooth_compose::play::Held;
use smooth_compose::{Backdrop, Bitmap, Gfx, GlassStyle, Layer};
use smooth_core::config::Edge;
use smooth_core::desktop::{clamp_box, grid_cols, slot_at, BODY_PAD, HEADER_H, MIN_W, TILE_W};
use smooth_core::{rect, Rect};
use smooth_motion::Motion;
use smooth_platform::util::Monitor;
use smooth_platform::wins::DeskZOrder;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;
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
    Header,
    ResizeSe,
    Body,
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
    style: GlassStyle,
    wall: Option<Layer>,
    lens: Lens,
    pub boxes: HashMap<u32, Surface>,
    order: Vec<u32>,
    region: Vec<(i32, i32, i32, i32, i32)>,
    held: Option<Held>,
    shown: bool,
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
            style: GlassStyle::new(gfx, Backdrop::Solid, scale, Self::shadow(st), (0.0, 1.0))?.with_blur(14.0 * scale),
            wall: None,
            lens: Lens::new(gfx)?,
            boxes: HashMap::new(),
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
        self.style = GlassStyle::new(&self.gfx, backdrop, self.scale, Self::shadow(st), (0.0, 1.0))?.with_blur(14.0 * self.scale);
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let mut done = Ok(());
        for s in self.boxes.values_mut() {
            done = done.and(s.redo(&cx, &self.style));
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
            let _ = s.page.settle();
        }
    }

    pub fn recover(&mut self, st: &State, motion: Motion, solid: bool, wall: Option<&Rc<Bitmap>>) -> Result<()> {
        let r = self.restyle(st, motion, solid, wall);
        self.settle();
        r
    }

    /// Sync surfaces for boxes belonging to this monitor. Returns `true` when the layer just became visible.
    pub fn refresh(&mut self, st: &State, motion: Motion, dirty: u32, active_box: Option<u32>) -> Result<bool> {
        let active: Vec<&smooth_core::desktop::DesktopBox> =
            if st.cfg.desktop.enabled && !st.cfg.desktop.hidden { st.cfg.desktop.boxes.iter().filter(|b| b.monitor == self.key || (self.m.primary && b.monitor.is_empty())).collect() } else { vec![] };

        let want_ids: Vec<u32> = active.iter().map(|b| b.id).collect();
        let kids = self.root.Children()?;
        self.boxes.retain(|id, s| {
            let keep = want_ids.contains(id);
            if !keep {
                let _ = kids.Remove(&s.glass.root);
            }
            keep
        });
        self.order = want_ids;

        let work = self.work_rect(st);
        let size = (self.m.w as f32, self.m.h as f32);
        let cx = Cx { gfx: &self.gfx, st, motion, ctx: self.ctx, scale: self.scale, lens: &self.lens };
        let mut failed = Ok(());
        for b in active {
            let r = clamp_box(b.rect(), work, b.collapsed);
            let what = What::DesktopBox(b.id);
            if let Some(s) = self.boxes.get_mut(&b.id) {
                let spring = if active_box == Some(b.id) { None } else { motion.follow() };
                if let Err(e) = s.update(&cx, &what, r, dirty, spring) {
                    if failed.is_ok() {
                        failed = Err(e);
                    }
                }
            } else {
                match Surface::new(&cx, &self.style, size, &what, r, (0.5, 0.0)) {
                    Ok(s) => {
                        let res = kids.InsertAtTop(&s.glass.root).and_then(|_| s.glass.show());
                        if let Err(e) = res {
                            if failed.is_ok() {
                                failed = Err(e);
                            }
                        }
                        self.boxes.insert(b.id, s);
                    }
                    Err(e) => {
                        if failed.is_ok() {
                            failed = Err(e);
                        }
                    }
                }
            }
        }

        let was_shown = self.shown;
        self.mask(st);
        failed.map(|()| !was_shown && self.shown)
    }

    /// Update `desk_input` window region so only visible boxes accept mouse input and the rest of the desktop is click-through.
    fn mask(&mut self, st: &State) {
        let k = self.scale;
        let mut v = Vec::with_capacity(self.order.len());
        for id in &self.order {
            if let Some(s) = self.boxes.get(id) {
                let r = px(s.rect, k);
                let radius = (views::radius(st, &s.what, (s.rect.w, s.rect.h)) * k) as i32;
                v.push((r.x as i32, r.y as i32, r.right() as i32, r.bottom() as i32, radius));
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

    pub fn sync_zorder(&self, anchor: DeskZOrder) {
        if self.shown {
            win::place_desktop_zorder(self.show, self.input, anchor);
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
            let Some((lx, ly)) = s.local(x, y) else { continue };
            let collapsed = st.cfg.desktop.boxes.iter().find(|b| b.id == *id).is_some_and(|b| b.collapsed);
            if !st.cfg.desktop.locked && !collapsed && lx >= s.rect.w - RESIZE_GRIP && ly >= s.rect.h - RESIZE_GRIP {
                return Some((*id, DeskZone::ResizeSe));
            }
            if let Some(place) = s.page.hit(lx, ly) {
                return Some((*id, DeskZone::Spot(place)));
            }
            if ly < HEADER_H {
                return Some((*id, DeskZone::Header));
            }
            return Some((*id, DeskZone::Body));
        }
        None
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
            if b.collapsed {
                return Some((*id, Some(b.items.len())));
            }
            let body_w = (s.rect.w - 2.0 * BODY_PAD).max(1.0);
            let cols = grid_cols(body_w);
            let cell_w = body_w / cols as f32;
            let rel_x = (lx - BODY_PAD).max(0.0) * (TILE_W / cell_w);
            let rel_y = (ly - HEADER_H - BODY_PAD).max(0.0) + s.page.body_scroll();
            return Some((*id, Some(slot_at(rel_x, rel_y, cols, b.items.len()))));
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
        }
        if let Some(v) = &self.held {
            v.at(x as f32, y as f32)?;
        }
        Ok(())
    }

    pub fn let_go(&mut self) {
        if let Some(v) = self.held.take() {
            let _ = self.root.Children().and_then(|c| c.Remove(&v.root));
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
        let mut next: Option<Instant> = None;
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
        crate::drop::refuse(self.input);
        win::destroy(self.input);
        win::destroy(self.show);
    }
}
