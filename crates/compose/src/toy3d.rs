//! Small toys for the desktop. Only the toys see perspective. The glass and its live
//! backdrop stay flat, and the compositor follows the rim even while it is moving.
use crate::glass::{fade, go, put, scale, span, ui_color};
use crate::{Bitmap, Gfx, Glass, Layer, Painter};
use smooth_motion::{Motion, Style};
use smooth_shapes::color::{rgb, Color};
use smooth_shapes::{rect, Rect};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::UI::Composition::*;
use windows_numerics::{Matrix4x4, Vector2, Vector3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reaction {
    Sparkle,
    Heart,
    Launch,
}

const ANGLE: &HSTRING = h!("RotationAngleInDegrees");

fn detach(v: &impl Interface) {
    if let Ok(v) = v.cast::<Visual>() {
        let _ = v.Parent().and_then(|p| p.Children()).and_then(|kids| kids.Remove(&v));
    }
}

fn expression(c: &Compositor, glass: &Glass, formula: &HSTRING) -> Result<ExpressionAnimation> {
    let a = c.CreateExpressionAnimationWithExpression(formula)?;
    a.SetReferenceParameter(h!("g"), glass.shape_props())?;
    Ok(a)
}

fn frames(c: &Compositor, time: Duration, keys: &[(f32, f32)]) -> Result<ScalarKeyFrameAnimation> {
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.SetDuration(span(time))?;
    for &(t, value) in keys {
        a.InsertKeyFrame(t, value)?;
    }
    Ok(a)
}

// A 16 DIP tile shared by the badge and the particle atlas.
fn icon(p: &Painter, at: Rect, kind: Reaction, color: Color) {
    let outline = match kind {
        Reaction::Sparkle => vec![(8., 0.), (9.6, 5.), (11., 6.4), (16., 8.), (11., 9.6), (9.6, 11.), (8., 16.), (6.4, 11.), (5., 9.6), (0., 8.), (5., 6.4), (6.4, 5.)],
        Reaction::Heart => {
            p.circle(at.x + 5., at.y + 6., 4., color);
            p.circle(at.x + 11., at.y + 6., 4., color);
            vec![(2., 8.6), (5., 6.), (11., 6.), (14., 8.6), (8., 15.)]
        }
        Reaction::Launch => vec![(10., 0.), (2., 9.), (7., 9.), (5., 16.), (14., 6.), (9., 6.)],
    };
    p.contours(&[outline], at, color);
}

/// A peeking mascot. The hover, roll and hop have independent axes so a pointer
/// leaving during a hop cannot interrupt its landing.
pub struct BuddyRig {
    anchor: ContainerVisual,
    position: ExpressionAnimation,
    perspective: ContainerVisual,
    clearance: ExpressionAnimation,
    figure: ContainerVisual,
    pitch: ContainerVisual,
    yaw: ContainerVisual,
    layer: Layer,
    shadow: DropShadow,
    shadow_on: bool,
    bubble: Layer,
    badge: Cell<Option<Reaction>>,
    dip_size: f32,
    scale: f32,
    anchor_x: f32,
    overhang_dip: f32,
    min_y_px: f32,
    hover_at: Cell<Option<(f32, f32)>>,
    roll: Cell<f32>,
}

impl BuddyRig {
    /// `anchor_x` is the fraction of the glass width under the centre of the paws.
    /// `overhang_dip` is how much of the picture peeks above the rim.
    #[allow(clippy::too_many_arguments)]
    pub fn new(gfx: &Rc<Gfx>, glass: &Glass, bitmap: &Bitmap, dip_size: f32, scale: f32, anchor_x: f32, overhang_dip: f32, min_y_px: f32) -> Result<Self> {
        let c = &gfx.compositor;
        let anchor = c.CreateContainerVisual()?;
        let position = expression(c, glass, h!("Vector3(g.px - g.w * g.ax + g.w * fraction - halfWidth, Max(minY, g.py - g.h * g.ay - overhang), 0)"))?;
        let perspective = c.CreateContainerVisual()?;
        let figure = c.CreateContainerVisual()?;
        let pitch = c.CreateContainerVisual()?;
        let yaw = c.CreateContainerVisual()?;
        // A hop and the hover lift can still take the head above a clamped
        // anchor. Give back just that much travel, leaving the hit box still.
        let clearance = c.CreateExpressionAnimationWithExpression(h!("Max(0, minY - rim.Offset.Y - hop.Offset.Y + side * (hop.Scale.Y * tilt.Scale.Y - 1))"))?;
        clearance.SetReferenceParameter(h!("rim"), &anchor)?;
        clearance.SetReferenceParameter(h!("hop"), &figure)?;
        clearance.SetReferenceParameter(h!("tilt"), &pitch)?;
        figure.SetRotationAxis(Vector3::unit_y())?;
        pitch.SetRotationAxis(Vector3::unit_x())?;
        yaw.SetRotationAxis(Vector3::unit_y())?;

        let layer = gfx.layer()?;
        let shadow = c.CreateDropShadow()?;
        shadow.SetMask(layer.brush())?;
        shadow.SetOpacity(0.32)?;
        layer.visual.SetShadow(&shadow)?;
        let bubble = gfx.layer()?;
        bubble.visual.SetOpacity(0.0)?;
        yaw.Children()?.InsertAtTop(&layer.visual)?;
        pitch.Children()?.InsertAtTop(&yaw)?;
        figure.Children()?.InsertAtTop(&pitch)?;
        perspective.Children()?.InsertAtTop(&figure)?;
        anchor.Children()?.InsertAtTop(&perspective)?;
        anchor.Children()?.InsertAtTop(&bubble.visual)?;
        let mut rig = Self {
            anchor,
            position,
            perspective,
            clearance,
            figure,
            pitch,
            yaw,
            layer,
            shadow,
            shadow_on: true,
            bubble,
            badge: Cell::new(None),
            dip_size,
            scale,
            anchor_x,
            overhang_dip,
            min_y_px,
            hover_at: Cell::new(None),
            roll: Cell::new(0.0),
        };
        rig.set_bitmap(bitmap, dip_size, scale)?;
        glass.above.Children()?.InsertAtTop(&rig.anchor)?;
        Ok(rig)
    }

    pub fn set_bitmap(&mut self, bitmap: &Bitmap, dip_size: f32, scale: f32) -> Result<()> {
        self.layer.paint(dip_size, dip_size, scale, |p| p.image_fit(bitmap, p.area(), 1.0))?;
        self.layer.stretch()?;
        self.dip_size = dip_size;
        self.set_placement(self.anchor_x, self.overhang_dip, self.min_y_px, scale)
    }

    pub fn set_placement(&mut self, anchor_x: f32, overhang_dip: f32, min_y_px: f32, scale: f32) -> Result<()> {
        let side = self.dip_size * scale;
        let pivot = Vector3::new(side * 0.5, side, 0.0);
        self.layer.visual.SetSize(Vector2::new(side, side))?;
        self.layer.visual.SetCenterPoint(pivot)?;
        for v in [&self.perspective, &self.figure, &self.pitch, &self.yaw] {
            v.SetCenterPoint(pivot)?;
        }
        // CenterPoint governs scale and rotation. Translate the projection itself
        // to the same vanishing point, at the bottom row of the PNG.
        let project = Matrix4x4::perspective_projection(520.0 * scale);
        self.perspective.SetTransformMatrix(Matrix4x4::translation(-pivot.X, -pivot.Y, 0.0) * project * Matrix4x4::translation(pivot.X, pivot.Y, 0.0))?;
        self.shadow.SetBlurRadius(5.0 * scale)?;
        self.shadow.SetOffset(Vector3::new(0.0, 2.5 * scale, 0.0))?;
        self.position.SetScalarParameter(h!("fraction"), anchor_x)?;
        self.position.SetScalarParameter(h!("halfWidth"), pivot.X)?;
        self.position.SetScalarParameter(h!("overhang"), overhang_dip * scale)?;
        self.position.SetScalarParameter(h!("minY"), min_y_px)?;
        self.anchor.StartAnimation(h!("Offset"), &self.position)?;
        self.clearance.SetScalarParameter(h!("minY"), min_y_px)?;
        self.clearance.SetScalarParameter(h!("side"), side)?;
        self.perspective.StartAnimation(h!("Offset.Y"), &self.clearance)?;
        if self.scale != scale {
            self.badge.set(None);
        }
        self.bubble.visual.SetCenterPoint(Vector3::new(12.0 * scale, 12.0 * scale, 0.0))?;
        self.bubble.visual.SetOffset(Vector3::new(side - 5.0 * scale, 0.0, 0.0))?;
        self.anchor_x = anchor_x;
        self.overhang_dip = overhang_dip;
        self.min_y_px = min_y_px;
        self.scale = scale;
        Ok(())
    }

    pub fn hit_rect_dip(&self, box_rect: Rect) -> Rect {
        let x = box_rect.x + box_rect.w * self.anchor_x - self.dip_size * 0.5;
        let y = (box_rect.y - self.overhang_dip).max(self.min_y_px / self.scale);
        rect(x, y, self.dip_size, self.dip_size)
    }

    pub fn set_visible(&self, on: bool) -> Result<()> {
        self.anchor.SetIsVisible(on)
    }

    /// Toggle the WinRT `DropShadow` on the mascot sprite to avoid an extra DWM blur pass in saving mode.
    pub fn set_shadow(&mut self, on: bool) -> Result<()> {
        if self.shadow_on == on {
            return Ok(());
        }
        if on {
            self.layer.visual.SetShadow(&self.shadow)?;
        } else {
            self.layer.visual.SetShadow(None::<&CompositionShadow>)?;
        }
        self.shadow_on = on;
        Ok(())
    }

    /// Both coordinates run from -1 to 1, with zero straight ahead.
    pub fn hover(&self, norm_x: f32, norm_y: f32, motion: Motion) -> Result<()> {
        if motion.reduced {
            return self.leave(motion);
        }
        let (x, y) = (norm_x.clamp(-1.0, 1.0), norm_y.clamp(-1.0, 1.0));
        let last = self.hover_at.get();
        let spring = motion.follow();
        if last.is_none() {
            scale(&self.pitch, None, 1.06, spring, Duration::ZERO)?;
        }
        // Compare each axis to its last issued target, so slow motion accumulates.
        let (mut u, mut v) = last.unwrap_or_default();
        if (x - u).abs() >= 0.02 {
            go(&self.yaw, ANGLE, None, 10.0 * x, spring, Duration::ZERO)?;
            u = x;
        }
        if (y - v).abs() >= 0.02 {
            go(&self.pitch, ANGLE, None, -6.0 * y, spring, Duration::ZERO)?;
            v = y;
        }
        self.hover_at.set(Some((u, v)));
        Ok(())
    }

    pub fn leave(&self, motion: Motion) -> Result<()> {
        if self.hover_at.get().is_some() {
            let spring = motion.follow();
            go(&self.pitch, ANGLE, None, 0.0, spring, Duration::ZERO)?;
            go(&self.yaw, ANGLE, None, 0.0, spring, Duration::ZERO)?;
            scale(&self.pitch, None, 1.0, spring, Duration::ZERO)?;
            self.hover_at.set(None);
        }
        self.lean(0.0, motion)
    }

    pub fn lean(&self, deg: f32, motion: Motion) -> Result<()> {
        let angle = if motion.reduced { 0.0 } else { deg.clamp(-16.0, 16.0) };
        if angle != self.roll.get() {
            go(&self.layer.visual, ANGLE, None, angle, motion.follow(), Duration::ZERO)?;
            self.roll.set(angle);
        }
        Ok(())
    }

    pub fn celebrate(&self, kind: Reaction, motion: Motion) -> Result<()> {
        if motion.reduced {
            return self.settle();
        }
        let time = motion.bloom();
        let c = self.figure.Compositor()?;
        if !motion.hop().is_zero() {
            crate::play::hop(&self.figure.cast()?, (0.0, -self.dip_size * self.scale * 0.22), time)?;
            let wiggle = frames(&c, time, &[(0.0, 0.0), (0.27, -19.0), (0.52, 14.0), (0.76, -5.0), (1.0, 0.0)])?;
            self.figure.StartAnimation(ANGLE, &wiggle)?;
        }

        if self.badge.get() != Some(kind) || self.bubble.stale() {
            self.bubble.paint(24.0, 24.0, self.scale, |p| {
                p.circle(12., 12., 11.5, Color::WHITE.alpha(0.96));
                p.stroke(p.area().inset(0.5, 0.5), 11.5, 1., rgb(0x554478).alpha(0.15));
                let color = match kind {
                    Reaction::Sparkle => rgb(0xffaf19),
                    Reaction::Heart => rgb(0xff487a),
                    Reaction::Launch => rgb(0x815bff),
                };
                icon(p, rect(4., 4., 16., 16.), kind, color);
            })?;
            self.badge.set(Some(kind));
        }
        let v = &self.bubble.visual;
        let pop = if motion.style == Style::Calm { 1.0 } else { 1.14 };
        let size = frames(&c, time, &[(0.0, 0.4), (0.26, pop), (0.46, 1.0), (1.0, 1.0)])?;
        v.StartAnimation(h!("Scale.X"), &size)?;
        v.StartAnimation(h!("Scale.Y"), &size)?;
        v.StartAnimation(h!("Offset.Y"), &frames(&c, time, &[(0.0, 12.0 * self.scale), (1.0, -8.0 * self.scale)])?)?;
        v.StartAnimation(h!("Opacity"), &frames(&c, time, &[(0.0, 0.0), (0.14, 1.0), (0.62, 1.0), (1.0, 0.0)])?)
    }

    pub fn settle(&self) -> Result<()> {
        for v in [&self.pitch, &self.yaw, &self.figure] {
            put(v, ANGLE, 0.0)?;
        }
        put(&self.layer.visual, ANGLE, 0.0)?;
        put(&self.figure, h!("Offset.Y"), 0.0)?;
        scale(&self.pitch, None, 1.0, None, Duration::ZERO)?;
        scale(&self.figure, None, 1.0, None, Duration::ZERO)?;
        self.hover_at.set(None);
        self.roll.set(0.0);
        let v = &self.bubble.visual;
        scale(v, None, 1.0, None, Duration::ZERO)?;
        put(v, h!("Offset.Y"), 0.0)?;
        fade(v, None, 0.0, Duration::ZERO, Duration::ZERO)
    }
}

impl Drop for BuddyRig {
    fn drop(&mut self) {
        // The clearance expression refers back to the anchor.
        let _ = self.perspective.StopAnimation(h!("Offset.Y"));
        detach(&self.anchor);
    }
}

/// Painted once per display scale and graphics device. Bursts borrow only brushes.
pub struct SparkleAtlas {
    star: CompositionSurfaceBrush,
    heart: CompositionSurfaceBrush,
    dot: CompositionSurfaceBrush,
    ring: CompositionSurfaceBrush,
    generation: u64,
    sequence: Cell<u32>,
}

impl SparkleAtlas {
    pub fn new(gfx: &Rc<Gfx>, scale: f32) -> Result<Self> {
        let tile = |side: f32, draw: fn(&Painter)| -> Result<CompositionSurfaceBrush> {
            let layer = gfx.layer()?;
            layer.paint(side, side, scale, |p| draw(p))?;
            layer.stretch()?;
            Ok(layer.brush().clone())
        };
        let star = tile(16.0, |p| icon(p, p.area(), Reaction::Sparkle, Color::WHITE))?;
        let heart = tile(16.0, |p| icon(p, p.area(), Reaction::Heart, rgb(0xff628f)))?;
        let dot = tile(16.0, |p| {
            p.fill_gradient(p.area().inset(2., 2.), 6., &[(0., rgb(0xfff5a8)), (1., rgb(0xff9a19))], false);
            p.circle(6.2, 5.8, 1.8, Color::WHITE.alpha(0.9));
        })?;
        let ring = tile(32.0, |p| {
            p.stroke(p.area().inset(2.5, 2.5), 13.5, 2.4, Color::WHITE);
            p.stroke(p.area().inset(4.5, 4.5), 11.5, 1.0, Color::WHITE.alpha(0.45));
        })?;
        Ok(Self { star, heart, dot, ring, generation: gfx.generation(), sequence: Cell::new(0) })
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }
}

pub struct SparkleBurst {
    root: ContainerVisual,
    until: Instant,
}

impl SparkleBurst {
    pub fn spawn(gfx: &Rc<Gfx>, host: &ContainerVisual, atlas: &SparkleAtlas, origin_px: (f32, f32), accent: Color, scale: f32, motion: Motion) -> Result<Option<Self>> {
        if motion.reduced {
            return Ok(None);
        }
        let c = &gfx.compositor;
        let time = motion.bloom();
        let root = c.CreateContainerVisual()?;
        root.SetOffset(Vector3::new(origin_px.0, origin_px.1, 0.0))?;
        root.SetTransformMatrix(Matrix4x4::perspective_projection(420.0 * scale))?;

        let star = c.CreateMaskBrush()?;
        star.SetSource(&c.CreateColorBrushWithColor(ui_color(accent.mix(Color::WHITE, 0.32)))?)?;
        star.SetMask(&atlas.star)?;
        let brushes: [CompositionBrush; 3] = [star.cast()?, atlas.heart.cast()?, atlas.dot.cast()?];
        let opacity = frames(c, time, &[(0.0, 0.0), (0.1, 1.0), (0.66, 1.0), (1.0, 0.0)])?;
        let size = c.CreateVector3KeyFrameAnimation()?;
        size.SetDuration(span(time))?;
        for (t, k) in [(0.0, 0.35), (0.24, 1.24), (1.0, 0.0)] {
            size.InsertKeyFrame(t, Vector3::new(k, k, k))?;
        }

        let kids = root.Children()?;
        // Expanding accent shockwave ring right around the clicked icon or poked mascot.
        let ring_mask = c.CreateMaskBrush()?;
        ring_mask.SetSource(&c.CreateColorBrushWithColor(ui_color(accent.mix(Color::WHITE, 0.35)))?)?;
        ring_mask.SetMask(&atlas.ring)?;
        let ring_side = 44.0 * scale;
        let ring_half = ring_side * 0.5;
        let ring_vis = c.CreateSpriteVisual()?;
        ring_vis.SetBrush(&ring_mask)?;
        ring_vis.SetSize(Vector2::new(ring_side, ring_side))?;
        ring_vis.SetOffset(Vector3::new(-ring_half, -ring_half, 0.0))?;
        ring_vis.SetCenterPoint(Vector3::new(ring_half, ring_half, 0.0))?;
        let ring_time = time.mul_f32(0.75);
        let ring_ease = c.CreateCubicBezierEasingFunction(Vector2::new(0.16, 1.0), Vector2::new(0.3, 1.0))?;
        let ring_scale = c.CreateVector3KeyFrameAnimation()?;
        ring_scale.SetDuration(span(ring_time))?;
        ring_scale.InsertKeyFrame(0.0, Vector3::new(0.28, 0.28, 1.0))?;
        let ring_end = if motion.style == Style::Calm { 1.25 } else { 1.65 };
        ring_scale.InsertKeyFrameWithEasingFunction(1.0, Vector3::new(ring_end, ring_end, 1.0), &ring_ease)?;
        let ring_op = frames(c, ring_time, &[(0.0, 0.0), (0.14, 0.85), (0.55, 0.40), (1.0, 0.0)])?;
        ring_vis.StartAnimation(h!("Scale"), &ring_scale)?;
        ring_vis.StartAnimation(h!("Opacity"), &ring_op)?;
        kids.InsertAtTop(&ring_vis)?;

        let seq = atlas.sequence.get().wrapping_add(1);
        atlas.sequence.set(seq);
        let mut seed = seq.wrapping_mul(0x9e3779b9);
        let mut sample = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let linear = c.CreateLinearEasingFunction()?;
        let reach = if motion.style == Style::Calm { 0.55 } else { 1.0 } * scale;
        for i in 0..11 {
            let particle = c.CreateSpriteVisual()?;
            let side = (12.0 + 6.0 * sample()) * scale;
            let half = side * 0.5;
            particle.SetBrush(&brushes[i % 3])?;
            particle.SetSize(Vector2::new(side, side))?;
            particle.SetCenterPoint(Vector3::new(half, half, 0.0))?;
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            particle.SetRotationAxis(Vector3::new(sign, 0.5 + sample(), 0.45).normalize())?;

            // Linear interpolation avoids an ease at every sample of the arc.
            // Depth brings alternating particles towards the viewer.
            let angle = (i as f32 - 5.0 + (sample() - 0.5) * 0.65) * 0.24;
            let (dx, dy) = angle.sin_cos();
            let speed = (104.0 + sample() * 52.0) * reach;
            let depth = sign * (18.0 + sample() * 38.0) * reach;
            let path = c.CreateVector3KeyFrameAnimation()?;
            path.SetDuration(span(time))?;
            for step in 0..=8 {
                let t = step as f32 / 8.0;
                let offset = Vector3::new(dx * speed * t - half, (100.0 * reach * t - dy * speed) * t - half, depth * t);
                path.InsertKeyFrameWithEasingFunction(t, offset, &linear)?;
            }
            let spin = c.CreateScalarKeyFrameAnimation()?;
            spin.SetDuration(span(time))?;
            spin.InsertKeyFrame(0.0, 0.0)?;
            spin.InsertKeyFrameWithEasingFunction(1.0, 360.0 + 180.0 * sample(), &linear)?;
            particle.StartAnimation(h!("Offset"), &path)?;
            particle.StartAnimation(ANGLE, &spin)?;
            particle.StartAnimation(h!("Scale"), &size)?;
            particle.StartAnimation(h!("Opacity"), &opacity)?;
            kids.InsertAtTop(&particle)?;
        }
        host.Children()?.InsertAtTop(&root)?;
        Ok(Some(Self { root, until: Instant::now() + time + Duration::from_millis(40) }))
    }

    pub fn until(&self) -> Instant {
        self.until
    }
}

impl Drop for SparkleBurst {
    fn drop(&mut self) {
        detach(&self.root);
    }
}

/// Flat light in the same clip as the page. Only the brush centre changes on
/// ordinary pointer moves, even while the glass itself is changing shape.
pub struct CardSheen {
    visual: SpriteVisual,
    brush: CompositionRadialGradientBrush,
    stops: [CompositionColorGradientStop; 4],
    tint: Cell<Option<(Color, bool)>>,
    radius: Cell<f32>,
    visible: Cell<bool>,
}

impl CardSheen {
    pub fn new(gfx: &Rc<Gfx>, glass: &Glass) -> Result<Self> {
        let c = &gfx.compositor;
        let visual = c.CreateSpriteVisual()?;
        let brush = c.CreateRadialGradientBrush()?;
        brush.SetMappingMode(CompositionMappingMode::Absolute)?;
        let stop = |at| -> Result<CompositionColorGradientStop> {
            let s = c.CreateColorGradientStopWithOffsetAndColor(at, ui_color(Color::WHITE.alpha(0.0)))?;
            brush.ColorStops()?.Append(&s)?;
            Ok(s)
        };
        let stops = [stop(0.0)?, stop(0.36)?, stop(0.72)?, stop(0.96)?];
        visual.SetBrush(&brush)?;
        visual.SetOpacity(0.0)?;
        visual.StartAnimation(h!("Offset"), &expression(c, glass, h!("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?)?;
        visual.StartAnimation(h!("Size"), &expression(c, glass, h!("Vector2(g.w, g.h)"))?)?;
        glass.insert_under_content(&visual.cast()?)?;
        Ok(Self { visual, brush, stops, tint: Cell::new(None), radius: Cell::new(0.0), visible: Cell::new(false) })
    }

    pub fn move_to(&self, local_px: (f32, f32), radius_px: f32, accent: Color, dark: bool, motion: Motion) -> Result<()> {
        self.brush.SetEllipseCenter(Vector2::new(local_px.0, local_px.1))?;
        let radius = radius_px.max(1.0);
        if self.radius.get() != radius {
            self.brush.SetEllipseRadius(Vector2::new(radius, radius))?;
            self.radius.set(radius);
        }
        if self.tint.get() != Some((accent, dark)) {
            let peak = if dark { 0.14 } else { 0.22 };
            for (stop, (white, strength)) in self.stops.iter().zip([(0.85, 1.0), (0.52, 0.59), (0.25, 0.13), (0.25, 0.0)]) {
                stop.SetColor(ui_color(accent.mix(Color::WHITE, white).alpha(peak * strength)))?;
            }
            self.tint.set(Some((accent, dark)));
        }
        if !self.visible.get() {
            fade(&self.visual, None, 1.0, motion.content_in(), Duration::ZERO)?;
            self.visible.set(true);
        }
        Ok(())
    }

    pub fn hide(&self, motion: Motion) -> Result<()> {
        if self.visible.get() {
            fade(&self.visual, None, 0.0, motion.content_out(), Duration::ZERO)?;
            self.visible.set(false);
        }
        Ok(())
    }

    pub fn settle(&self) -> Result<()> {
        fade(&self.visual, None, 0.0, Duration::ZERO, Duration::ZERO)?;
        self.visible.set(false);
        Ok(())
    }
}

impl Drop for CardSheen {
    fn drop(&mut self) {
        detach(&self.visual);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{springs, Shape};
    use windows::System::DispatcherQueueController;
    use windows::Win32::System::WinRT::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    fn dispatcher() -> Result<DispatcherQueueController> {
        let options = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        unsafe { CreateDispatcherQueueController(options) }
    }

    fn card(gfx: &Rc<Gfx>) -> Result<Glass> {
        let glass = Glass::new(gfx, (800.0, 600.0))?;
        glass.set_anchor(0.5, 1.0)?;
        glass.move_to(Shape { rect: rect(40., 80., 300., 200.), radius: 18. }, None)?;
        glass.show()?;
        Ok(glass)
    }

    fn picture() -> Rc<Bitmap> {
        Bitmap::new(192, 192, vec![255; 192 * 192 * 4])
    }

    #[test]
    fn buddy_rig_binds_unclipped_clamps_top_and_settles_cleanly() -> Result<()> {
        let _queue = dispatcher()?;
        let gfx = Gfx::new()?;
        let glass = card(&gfx)?;
        let motion = Motion::default();
        let bitmap = picture();
        let mut buddy = BuddyRig::new(&gfx, &glass, &bitmap, 48., 1.5, 0.75, 48., 6.)?;
        assert_eq!(buddy.anchor.Parent()?, glass.above);
        assert!(glass.above.Clip().is_err());
        assert_eq!(buddy.perspective.TransformMatrix()?.M34, -1.0 / 780.0);
        assert_eq!(buddy.figure.CenterPoint()?, Vector3::new(36., 72., 0.));
        assert_eq!(buddy.hit_rect_dip(rect(20., 1., 200., 100.)), rect(146., 4., 48., 48.));
        assert_eq!(buddy.hit_rect_dip(rect(20., 72., 200., 100.)), rect(146., 24., 48., 48.));
        buddy.set_visible(false)?;
        assert!(!buddy.anchor.IsVisible()?);
        buddy.set_visible(true)?;
        buddy.hover(2., -1., motion)?;
        buddy.hover(0.99, -0.99, motion)?;
        assert_eq!(buddy.hover_at.get(), Some((1., -1.)));
        buddy.lean(-30., motion)?;
        assert_eq!(buddy.roll.get(), -16.);
        for kind in [Reaction::Sparkle, Reaction::Heart, Reaction::Launch] {
            buddy.celebrate(kind, motion)?;
        }
        buddy.leave(motion)?;
        buddy.set_bitmap(&picture(), 60., 2.)?;
        buddy.set_placement(0.25, 50., 10., 2.)?;
        assert_eq!(buddy.figure.CenterPoint()?, Vector3::new(60., 120., 0.));
        assert_eq!(buddy.hit_rect_dip(rect(20., 0., 200., 100.)), rect(40., 5., 60., 60.));
        buddy.settle()?;
        assert!(springs::rest(Instant::now()).is_none());
        assert_eq!(buddy.bubble.visual.Opacity()?, 0.);
        let reduced = Motion { reduced: true, ..motion };
        buddy.hover(1., 1., reduced)?;
        buddy.lean(12., reduced)?;
        buddy.celebrate(Reaction::Heart, reduced)?;
        assert!(buddy.hover_at.get().is_none());
        assert_eq!(buddy.roll.get(), 0.);
        assert_eq!(buddy.bubble.visual.Opacity()?, 0.);
        assert!(springs::rest(Instant::now()).is_none());
        drop(buddy);
        assert_eq!(glass.above.Children()?.Count()?, 0);
        Ok(())
    }

    #[test]
    fn sparkle_burst_returns_bounded_deadline_respects_reduced_and_cleans_up() -> Result<()> {
        let _queue = dispatcher()?;
        let gfx = Gfx::new()?;
        let host = gfx.compositor.CreateContainerVisual()?;
        let atlas = SparkleAtlas::new(&gfx, 1.5)?;
        assert_eq!(atlas.generation(), gfx.generation());
        let spawn = |motion| SparkleBurst::spawn(&gfx, &host, &atlas, (100., 100.), rgb(0x64adff), 1.5, motion);
        assert!(spawn(Motion { reduced: true, ..Default::default() })?.is_none());
        assert_eq!(host.Children()?.Count()?, 0);
        for speed in [smooth_motion::Speed::Relaxed, smooth_motion::Speed::Normal, smooth_motion::Speed::Snappy] {
            let motion = Motion { speed, ..Default::default() };
            let duration = motion.bloom() + Duration::from_millis(40);
            let start = Instant::now();
            let burst = spawn(motion)?.unwrap();
            assert!((start + duration..=Instant::now() + duration).contains(&burst.until()));
            assert_eq!(burst.root.Parent()?, host);
            assert_eq!(burst.root.TransformMatrix()?.M34, -1.0 / 630.0);
            assert_eq!(burst.root.Children()?.Count()?, 12);
            drop(burst);
            assert_eq!(host.Children()?.Count()?, 0);
        }
        Ok(())
    }

    #[test]
    fn card_sheen_inserts_under_content_and_fades_out_cleanly() -> Result<()> {
        let _queue = dispatcher()?;
        let gfx = Gfx::new()?;
        let glass = card(&gfx)?;
        let style = crate::GlassStyle::new(&gfx, crate::Backdrop::Live, 1.0, (0.0, 1.0), (0.0, 1.0))?;
        glass.style(&style, &smooth_shapes::color::Palette::new(true, rgb(0x5577ff), 1.0))?;
        let body = glass.content.Parent()?;
        let children = || -> Result<Vec<Visual>> { Ok(body.Children()?.into_iter().collect()) };
        let before = children()?;
        let backdrop = before[0].cast::<SpriteVisual>()?;
        let brush = backdrop.Brush()?;
        let sheen = CardSheen::new(&gfx, &glass)?;
        assert_eq!(sheen.visual.Parent()?, body);
        assert_eq!(sheen.visual.Opacity()?, 0.0);
        let mut expected = before.clone();
        assert_eq!(expected.last(), Some(&glass.content.cast::<Visual>()?));
        expected.insert(expected.len() - 1, sheen.visual.cast()?);
        assert_eq!(children()?, expected);
        let motion = Motion::default();
        sheen.move_to((15., 17.), 78., Color::WHITE, false, motion)?;
        sheen.move_to((25., 30.), 84., rgb(0x5577ff), true, motion)?;
        assert_eq!(sheen.brush.EllipseCenter()?, Vector2::new(25., 30.));
        assert_eq!(sheen.brush.EllipseRadius()?, Vector2::new(84., 84.));
        assert_eq!(sheen.stops[3].Color()?.A, 0);
        sheen.hide(motion)?;
        sheen.settle()?;
        assert_eq!(sheen.visual.Opacity()?, 0.);
        assert_eq!(backdrop.Brush()?, brush);
        for v in [&glass.root, &body, &backdrop.cast::<ContainerVisual>()?] {
            assert_eq!(v.TransformMatrix()?.M34, 0.);
        }
        drop(sheen);
        assert_eq!(children()?, before);
        Ok(())
    }

    // Pump the real dispatcher as in springs.rs. Keep the visuals alive through
    // the quiet interval so dropping them cannot mask a runaway animation.
    fn wakeups(duration: Duration) -> u32 {
        let start = Instant::now();
        let mut count = 0;
        while start.elapsed() < duration {
            springs::rest(Instant::now());
            std::thread::sleep(Duration::from_millis(2));
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                count += 1;
                unsafe { DispatchMessageW(&msg) };
            }
        }
        count
    }

    #[test]
    fn toy3d_animations_settle_to_zero_idle_wakeups() -> Result<()> {
        let _queue = dispatcher()?;
        let gfx = Gfx::new()?;
        let glass = card(&gfx)?;
        let buddy = BuddyRig::new(&gfx, &glass, &picture(), 48., 1., 0.5, 48., 0.)?;
        let sheen = CardSheen::new(&gfx, &glass)?;
        let motion = Motion::default();
        buddy.hover(0.8, -0.6, motion)?;
        buddy.lean(12., motion)?;
        buddy.celebrate(Reaction::Heart, motion)?;
        sheen.move_to((75., 84.), 100., Color::WHITE, true, motion)?;
        wakeups(Duration::from_millis(80));
        buddy.leave(motion)?;
        sheen.hide(motion)?;
        assert!(springs::rest(Instant::now()).is_some());
        wakeups(Duration::from_millis(1100));
        assert_eq!(springs::rest(Instant::now()), None);
        assert_eq!(wakeups(Duration::from_millis(500)), 0);
        Ok(())
    }
}
