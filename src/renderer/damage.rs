//! What changed between two frames (SPEC 43): the instances to send to the
//! GPU again and the part of the window to paint again.

use std::ops::Range;

use bytemuck::Pod;

use crate::ui::primitives::{ImageInstance, RectInstance, UiDrawList, UiGlyphInstance, UiLayer};
use crate::ui::surface::Cut;

/// A part of the window, in physical pixels: `[left, top, right, bottom]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area([f32; 4]);

impl Area {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self([x, y, x + w, y + h])
    }

    pub fn join(self, other: Self) -> Self {
        let ([a, b, c, d], [e, f, g, h]) = (self.0, other.0);
        Self([a.min(e), b.min(f), c.max(g), d.max(h)])
    }

    fn clipped(self, clip: [f32; 4]) -> Self {
        let [x, y, w, h] = clip;
        if w <= 0.0 || h <= 0.0 {
            return self;
        }
        let [a, b, c, d] = self.0;
        Self([a.max(x), b.max(y), c.min(x + w), d.min(y + h)])
    }

    fn is_empty(self) -> bool {
        self.0[2] <= self.0[0] || self.0[3] <= self.0[1]
    }

    /// The whole pixels it touches, inside a window of `size`:
    /// `[x, y, w, h]`.
    pub fn pixels(self, size: [u32; 2]) -> [u32; 4] {
        let (w, h) = (size[0] as f32, size[1] as f32);
        let low = |v: f32, max: f32| v.floor().clamp(0.0, max) as u32;
        let high = |v: f32, max: f32| v.ceil().clamp(0.0, max) as u32;
        let [x, y] = [low(self.0[0], w), low(self.0[1], h)];
        let [right, bottom] = [high(self.0[2], w), high(self.0[3], h)];
        [x, y, right.saturating_sub(x), bottom.saturating_sub(y)]
    }
}

/// An instance, with the pixels it can paint.
trait Painted: Pod {
    fn area(&self) -> Area;
}

impl Painted for RectInstance {
    fn area(&self) -> Area {
        let ([x, y], [w, h]) = (self.pos, self.size);
        // The quad of the shader has a pixel around, and its shadow.
        let mut area = Area::new(x - 1.0, y - 1.0, w + 2.0, h + 2.0);
        if self.shadow_color[3] > 0.0 {
            let pad = self.shadow_blur.max(0.0) * 2.0 + 2.0;
            let [dx, dy] = self.shadow_offset;
            area = area.join(Area::new(
                x + dx - pad,
                y + dy - pad,
                w + pad * 2.0,
                h + pad * 2.0,
            ));
        }
        area.clipped(self.clip)
    }
}

impl Painted for UiGlyphInstance {
    fn area(&self) -> Area {
        Area::new(self.pos[0], self.pos[1], self.size[0], self.size[1]).clipped(self.clip)
    }
}

impl Painted for ImageInstance {
    fn area(&self) -> Area {
        Area::new(self.pos[0], self.pos[1], self.size[0], self.size[1]).clipped(self.clip)
    }
}

/// How the instances of a kind changed.
struct Kind {
    old: usize,
    new: usize,
    /// Equal at the start of both lists, and at their end.
    before: usize,
    after: usize,
}

impl Kind {
    /// `same` compares also what is not in the instance.
    fn of<I: Painted>(old: &[I], new: &[I], same: impl Fn(usize, usize) -> bool) -> Self {
        if bytemuck::cast_slice::<I, u8>(old) == bytemuck::cast_slice::<I, u8>(new)
            && (0..new.len()).all(|i| same(i, i))
        {
            return Self {
                old: old.len(),
                new: new.len(),
                before: new.len(),
                after: 0,
            };
        }
        let equal = |a: usize, b: usize| equal(&old[a], &new[b]) && same(a, b);
        let shared = old.len().min(new.len());
        let before = (0..shared).take_while(|&i| equal(i, i)).count();
        let after = (0..shared - before)
            .take_while(|&i| equal(old.len() - 1 - i, new.len() - 1 - i))
            .count();
        Self {
            old: old.len(),
            new: new.len(),
            before,
            after,
        }
    }

    /// Adds to `area` what the ones that differ paint. `in_place`: they are
    /// told apart one by one.
    fn paint<I: Painted>(
        &self,
        old: &[I],
        new: &[I],
        same: impl Fn(usize, usize) -> bool,
        in_place: bool,
        area: &mut Option<Area>,
    ) {
        let mut add = |instance: &I| {
            let painted = instance.area();
            if !painted.is_empty() {
                *area = Some(area.map_or(painted, |a| a.join(painted)));
            }
        };
        let old_range = self.before..self.old - self.after;
        let new_range = self.before..self.new - self.after;
        if in_place {
            for i in old_range.filter(|&i| !equal(&old[i], &new[i]) || !same(i, i)) {
                add(&old[i]);
                add(&new[i]);
            }
        } else {
            old[old_range].iter().for_each(&mut add);
            new[new_range].iter().for_each(&mut add);
        }
    }

    /// The ones the GPU does not have in their place, when the first one is
    /// where it was.
    fn to_send(&self) -> Range<usize> {
        if self.old == self.new {
            self.before..self.new - self.after
        } else {
            self.before..self.new
        }
    }
}

fn equal<I: Pod>(a: &I, b: &I) -> bool {
    bytemuck::bytes_of(a) == bytemuck::bytes_of(b)
}

/// The order a list paints what did not change in: runs of a kind and of
/// its instances, numbered without the ones that changed. `len` says which
/// of the two lists it is, and `first` where each kind starts in it.
fn order(
    layers: &[UiLayer],
    first: [usize; 3],
    kinds: [&Kind; 3],
    len: fn(&Kind) -> usize,
) -> Vec<(usize, Range<usize>)> {
    let mut runs: Vec<(usize, Range<usize>)> = Vec::with_capacity(layers.len() * 2);
    for layer in layers {
        // As the renderer paints them.
        let ranges = [&layer.rects, &layer.images, &layer.glyphs];
        for (i, (range, kind)) in ranges.into_iter().zip(kinds).enumerate() {
            let skipped = len(kind) - kind.after - kind.before;
            let number = |at: u32| {
                let at = at as usize - first[i];
                at.min(kind.before).max(at.saturating_sub(skipped))
            };
            let (from, to) = (number(range.start), number(range.end));
            if from == to {
                continue;
            }
            match runs.last_mut() {
                Some((last, run)) if *last == i && run.end == from => run.end = to,
                _ => runs.push((i, from..to)),
            }
        }
    }
    runs
}

/// The instances of `layers`: rectangles, images and glyphs.
fn instances(layers: &[UiLayer]) -> [Range<usize>; 3] {
    let (Some(first), Some(last)) = (layers.first(), layers.last()) else {
        return Default::default();
    };
    let range = |a: &Range<u32>, b: &Range<u32>| a.start as usize..b.end as usize;
    [
        range(&first.rects, &last.rects),
        range(&first.images, &last.images),
        range(&first.glyphs, &last.glyphs),
    ]
}

/// What a frame changes of the last one.
pub struct Changes {
    pub rects: Range<usize>,
    pub images: Range<usize>,
    pub glyphs: Range<usize>,
    /// What to paint again; `None` when it is not known: all of it.
    pub areas: Option<Vec<Area>>,
}

impl Changes {
    /// Without a last frame.
    pub fn all(new: &UiDrawList) -> Self {
        Self {
            rects: 0..new.rects.len(),
            images: 0..new.images.len(),
            glyphs: 0..new.glyphs.len(),
            areas: None,
        }
    }

    /// Compares the parts between the layers `cuts`, and what is after them,
    /// each on its own.
    pub fn between(old: &mut UiDrawList, new: &mut UiDrawList, cuts: &[Cut]) -> Self {
        // Closes the last layer of both.
        let end = Cut {
            old: old.layers().len(),
            new: new.layers().len(),
            same: false,
        };
        let (old_layers, new_layers) = (old.layers().to_vec(), new.layers().to_vec());
        let mut areas = Some(Vec::new());
        let mut send = [NOTHING; 3];
        let mut from = Cut::default();
        for &to in cuts.iter().chain([&end]) {
            let old_layers = &old_layers[from.old..to.old];
            let new_layers = &new_layers[from.new..to.new];
            from = to;
            if to.same {
                // Where they were, unless something before them grew.
                let (was, is) = (instances(old_layers), instances(new_layers));
                for i in 0..3 {
                    if was[i].start != is[i].start {
                        join(&mut send[i], is[i].clone());
                    }
                }
                continue;
            }
            match (
                part((old, old_layers), (new, new_layers), &mut send),
                &mut areas,
            ) {
                (Ok(area), Some(areas)) => areas.extend(area),
                _ => areas = None,
            }
        }
        let [rects, images, glyphs] = send.map(|r| if r.is_empty() { 0..0 } else { r });
        Self {
            rects,
            images,
            glyphs,
            areas,
        }
    }
}

/// Starts a [`join`].
const NOTHING: Range<usize> = Range {
    start: usize::MAX,
    end: 0,
};

/// Widens `all` to have `range` too.
fn join(all: &mut Range<usize>, range: Range<usize>) {
    if !range.is_empty() {
        *all = all.start.min(range.start)..all.end.max(range.end);
    }
}

/// What a part of the lists, some layers of each, paints different. `Err`
/// if what did not change is painted in another order. Adds to `send` the
/// instances the GPU does not have in their place.
fn part(
    (old, old_layers): (&UiDrawList, &[UiLayer]),
    (new, new_layers): (&UiDrawList, &[UiLayer]),
    send: &mut [Range<usize>; 3],
) -> Result<Option<Area>, ()> {
    let (was, is) = (instances(old_layers), instances(new_layers));
    let first = |ranges: &[Range<usize>; 3]| [ranges[0].start, ranges[1].start, ranges[2].start];
    let (old_first, new_first) = (first(&was), first(&is));
    let ids = |list: &UiDrawList, at: usize| list.image_ids.get(at).copied();
    let same_id = |a: usize, b: usize| ids(old, old_first[1] + a) == ids(new, new_first[1] + b);
    let any = |_, _| true;
    let (old_rects, new_rects) = (&old.rects[was[0].clone()], &new.rects[is[0].clone()]);
    let (old_images, new_images) = (&old.images[was[1].clone()], &new.images[is[1].clone()]);
    let (old_glyphs, new_glyphs) = (&old.glyphs[was[2].clone()], &new.glyphs[is[2].clone()]);
    let rects = Kind::of(old_rects, new_rects, any);
    let images = Kind::of(old_images, new_images, same_id);
    let glyphs = Kind::of(old_glyphs, new_glyphs, any);
    let ends = |layers: &[UiLayer], first: [usize; 3]| -> Vec<[usize; 3]> {
        let end = |l: &UiLayer| {
            [
                l.rects.end as usize - first[0],
                l.images.end as usize - first[1],
                l.glyphs.end as usize - first[2],
            ]
        };
        layers.iter().map(end).collect()
    };
    let in_place = ends(old_layers, old_first) == ends(new_layers, new_first);
    let kinds = [&rects, &images, &glyphs];
    for (i, kind) in kinds.into_iter().enumerate() {
        let range = if old_first[i] == new_first[i] {
            kind.to_send()
        } else {
            0..kind.new
        };
        join(
            &mut send[i],
            range.start + new_first[i]..range.end + new_first[i],
        );
    }
    if !in_place
        && order(old_layers, old_first, kinds, |k| k.old)
            != order(new_layers, new_first, kinds, |k| k.new)
    {
        return Err(());
    }
    let mut area = None;
    rects.paint(old_rects, new_rects, any, in_place, &mut area);
    images.paint(old_images, new_images, same_id, in_place, &mut area);
    glyphs.paint(old_glyphs, new_glyphs, any, in_place, &mut area);
    Ok(area)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(rects: &[(f32, f32)]) -> UiDrawList {
        let mut list = UiDrawList::default();
        for &(x, w) in rects {
            list.push_rect(RectInstance::solid([x, 10.0], [w, 5.0], [1.0; 4]));
        }
        list
    }

    fn changes(old: &[(f32, f32)], new: &[(f32, f32)]) -> Changes {
        Changes::between(&mut list(old), &mut list(new), &[])
    }

    fn cut(at: usize) -> Cut {
        Cut {
            old: at,
            new: at,
            same: false,
        }
    }

    fn pixels(changes: &Changes) -> Option<[u32; 4]> {
        let areas = changes.areas.as_ref().expect("known areas");
        areas.first().map(|a| a.pixels([100, 100]))
    }

    #[test]
    fn the_same_frame_changes_nothing() {
        let same = changes(&[(0.0, 5.0), (20.0, 5.0)], &[(0.0, 5.0), (20.0, 5.0)]);
        assert_eq!(pixels(&same), None);
        assert!(same.rects.is_empty());
    }

    #[test]
    fn only_what_differs_is_painted_and_sent() {
        let old = [(0.0, 5.0), (20.0, 5.0), (40.0, 5.0), (60.0, 5.0)];
        let mut new = old;
        new[1] = (22.0, 5.0);
        let one = changes(&old, &new);
        // From where it was to where it is, with the pixel around.
        assert_eq!(pixels(&one), Some([19, 9, 9, 7]));
        assert_eq!(one.rects, 1..2);
        // One more: the ones after it move in the buffer, not in the window.
        let more = [old[0], old[1], (30.0, 5.0), old[2], old[3]];
        let added = changes(&old, &more);
        assert_eq!(pixels(&added), Some([29, 9, 7, 7]));
        assert_eq!(added.rects, 2..5);
        let removed = changes(&more, &old);
        assert_eq!(pixels(&removed), Some([29, 9, 7, 7]));
        assert_eq!(removed.rects, 2..4);
    }

    fn glyph(x: f32) -> UiGlyphInstance {
        UiGlyphInstance {
            pos: [x, 0.0],
            size: [5.0, 5.0],
            uv_min: [0.0; 2],
            uv_max: [5.0; 2],
            color: [1.0; 4],
            clip: [0.0; 4],
        }
    }

    /// `r` and `g` are a rectangle and a glyph, each kind at its next place
    /// from 0; `R` is a rectangle at 50. A bar starts a layer.
    fn painted(what: &str) -> UiDrawList {
        let mut list = UiDrawList::default();
        let (mut rects, mut glyphs) = (0.0, 0.0);
        for c in what.chars() {
            let rect = |x| RectInstance::solid([x, 0.0], [5.0, 5.0], [1.0; 4]);
            match c {
                'r' => list.push_rect(rect(rects)),
                'R' => list.push_rect(rect(50.0)),
                'g' => list.push_glyph(glyph(glyphs)),
                _ => list.finish_layer(),
            }
            rects += f32::from(u8::from(c == 'r'));
            glyphs += f32::from(u8::from(c == 'g'));
        }
        list
    }

    #[test]
    fn a_rectangle_may_part_a_layer() {
        let area = |old: &str, new: &str| {
            let changes = Changes::between(&mut painted(old), &mut painted(new), &[]);
            let areas = changes.areas?;
            Some(areas.first().map(|a| a.pixels([100, 100])))
        };
        // The highlight of a row, between two texts.
        let highlight = Some(Some([49, 0, 7, 6]));
        assert_eq!(area("rggg", "rg|Rgg"), highlight);
        assert_eq!(area("rg|Rgg", "rggg"), highlight);
        assert_eq!(area("rg|rg", "rg|rg"), Some(None));
        // The same ones, but the second rectangle now over the glyph.
        assert_eq!(area("rrg", "rg|r"), None);
    }

    #[test]
    fn each_part_has_its_area() {
        // The first part loses its highlight and the last one gets it.
        let (mut old, mut new) = (painted("rR|g|r"), painted("r|g|rR"));
        let changes = Changes::between(&mut old, &mut new, &[cut(1), cut(2)]);
        let areas = changes.areas.expect("known areas");
        let pixels: Vec<_> = areas.iter().map(|a| a.pixels([100, 100])).collect();
        assert_eq!(pixels, [[49, 0, 7, 6]; 2]);
    }

    #[test]
    fn what_was_repeated_is_sent_only_if_it_moved() {
        let same = Cut {
            same: true,
            ..cut(2)
        };
        // The glyph of the second part follows one more of the first.
        let changes =
            Changes::between(&mut painted("rg|g"), &mut painted("rgg|g"), &[cut(1), same]);
        assert_eq!(changes.glyphs, 1..3);
        assert!(changes.rects.is_empty());
        let still = Changes::between(&mut painted("rg|g"), &mut painted("Rg|g"), &[cut(1), same]);
        assert_eq!(still.rects, 0..1);
        assert!(still.glyphs.is_empty());
    }

    #[test]
    fn a_clip_and_a_shadow_count() {
        let mut rect = RectInstance::solid([10.0, 10.0], [20.0, 20.0], [1.0; 4]);
        rect.shadow_color = [0.0, 0.0, 0.0, 0.5];
        rect.shadow_blur = 4.0;
        assert_eq!(rect.area().pixels([100, 100]), [0, 0, 40, 40]);
        rect.clip = [12.0, 0.0, 6.0, 50.0];
        assert_eq!(rect.area().pixels([100, 100]), [12, 0, 6, 40]);
        rect.clip = [90.0, 90.0, 5.0, 5.0];
        assert!(rect.area().is_empty());
    }
}
