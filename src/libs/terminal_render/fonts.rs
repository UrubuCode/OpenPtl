//! Glyphs: from a character to a coverage mask, cached.
//!
//! `cosmic-text` shapes a lone character once to find which face holds it
//! (fallback included) and its glyph id; swash, which `cosmic-text` drives,
//! rasterises that glyph at the origin with no sub-pixel offset. Everything
//! after the first sight of a (character, weight, italic) is two map reads.
//!
//! Masks are cached by `CacheKey` — glyph id, font id, size, weight and the
//! italic flag — and never by colour: colour arrives at blend time.
//!
//! The advance is **ignored**. The renderer lays every glyph on its cell
//! origin, so the cell can be rounded to whole pixels without tracking.
//!
//! The `FontSystem` is built on first use: it reads every font on the machine,
//! and a screen of box drawing needs none.

use std::collections::HashMap;

use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FontSystem, Metrics as TextMetrics, Shaping, Style,
    SwashCache, SwashContent, Weight,
};

use super::types::Metrics;

/// A rasterised glyph, relative to its cell origin and baseline.
pub struct Mask {
    /// Pixels right of the origin to the mask's left edge.
    pub left: i32,
    /// Pixels above the baseline to the mask's top edge.
    pub top: i32,
    pub w: u32,
    pub h: u32,
    /// One coverage byte per pixel, or RGBA when `color`.
    pub data: Vec<u8>,
    pub color: bool,
}

pub struct Fonts {
    family: String,
    size: f32,
    system: Option<FontSystem>,
    swash: SwashCache,
    slots: HashMap<(char, u8), Option<usize>>,
    masks: Vec<Mask>,
    by_key: HashMap<CacheKey, Option<usize>>,
}

impl Fonts {
    pub fn new(family: &str, size_px: f32) -> Self {
        Fonts {
            family: family.to_owned(),
            size: size_px,
            system: None,
            swash: SwashCache::new(),
            slots: HashMap::new(),
            masks: Vec::new(),
            by_key: HashMap::new(),
        }
    }

    pub fn family(&self) -> &str {
        &self.family
    }

    pub fn size(&self) -> f32 {
        self.size
    }

    fn system(&mut self) -> &mut FontSystem {
        self.system
            .get_or_insert_with(crate::libs::terminal_fonts::system)
    }

    /// Does the machine have the configured family?
    pub fn has_family(&mut self) -> bool {
        let family = self.family.clone();
        self.system()
            .db()
            .faces()
            .any(|f| f.families.iter().any(|(name, _)| *name == family))
    }

    /// The name of any monospaced family the machine has.
    pub fn any_monospaced(&mut self) -> Option<String> {
        self.system()
            .db()
            .faces()
            .filter(|f| f.monospaced)
            .find_map(|f| f.families.first().map(|(n, _)| n.clone()))
    }

    /// Looks `c` up and returns its cache key, or `None` for a blank.
    fn shape(&mut self, c: char, bold: bool, italic: bool) -> Option<(CacheKey, Weight)> {
        if c.is_control() {
            return None;
        }
        let (family, size) = (self.family.clone(), self.size);
        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        let style = if italic { Style::Italic } else { Style::Normal };
        let attrs = Attrs::new()
            .family(Family::Name(&family))
            .weight(weight)
            .style(style);
        let system = self.system();
        let mut buffer = Buffer::new(system, TextMetrics::new(size, size * 1.2));
        buffer.set_size(None, None);
        buffer.set_text(c.encode_utf8(&mut [0; 4]), &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(system, false);
        let glyph = buffer.layout_runs().next()?.glyphs.first()?.clone();
        let flags = glyph.cache_key_flags;
        // Position zero: the cell origin, no sub-pixel bin.
        let (key, _, _) = CacheKey::new(
            glyph.font_id,
            glyph.glyph_id,
            size,
            (0.0, 0.0),
            glyph.font_weight,
            flags,
        );
        Some((key, glyph.font_weight))
    }

    fn rasterise(&mut self, key: CacheKey) -> Option<Mask> {
        // Disjoint fields, so the borrow checker lets both be used at once.
        let system = self
            .system
            .get_or_insert_with(crate::libs::terminal_fonts::system);
        let image = self.swash.get_image_uncached(system, key)?;
        if image.placement.width == 0 || image.placement.height == 0 {
            return None;
        }
        let color = match image.content {
            SwashContent::Mask => false,
            SwashContent::Color => true,
            SwashContent::SubpixelMask => return None,
        };
        Some(Mask {
            left: image.placement.left,
            top: image.placement.top,
            w: image.placement.width,
            h: image.placement.height,
            data: image.data,
            color,
        })
    }

    fn load(&mut self, c: char, bold: bool, italic: bool) -> Option<usize> {
        let (key, _) = self.shape(c, bold, italic)?;
        if let Some(found) = self.by_key.get(&key) {
            return *found;
        }
        let index = self.rasterise(key).map(|mask| {
            self.masks.push(mask);
            self.masks.len() - 1
        });
        self.by_key.insert(key, index);
        index
    }

    /// The mask of `c`, or `None` when it is blank or no face has it.
    pub fn glyph(&mut self, c: char, bold: bool, italic: bool) -> Option<&Mask> {
        let style = bold as u8 | (italic as u8) << 1;
        let slot = match self.slots.get(&(c, style)) {
            Some(slot) => *slot,
            None => {
                let slot = self.load(c, bold, italic);
                self.slots.insert((c, style), slot);
                slot
            }
        };
        slot.map(|i| &self.masks[i])
    }

    /// The cell this face and size give, in whole pixels.
    pub fn metrics(&mut self) -> Metrics {
        let size = self.size;
        let found = self.shape('M', false, false).and_then(|(key, weight)| {
            let advance = {
                let family = self.family.clone();
                let attrs = Attrs::new().family(Family::Name(&family));
                let system = self.system();
                let mut b = Buffer::new(system, TextMetrics::new(size, size * 1.2));
                b.set_text("M", &attrs, Shaping::Advanced, None);
                b.shape_until_scroll(system, false);
                b.layout_runs().next()?.glyphs.first()?.w
            };
            let font = self.system().get_font(key.font_id, weight)?;
            let m = font.as_swash().metrics(&[]).scale(size);
            Some((advance, m.ascent, m.descent, m.leading))
        });
        let (advance, ascent, descent, leading) =
            found.unwrap_or((size * 0.6, size * 0.9, size * 0.25, 0.0));
        // The whole line gap goes ABOVE the text, as GDI and DirectWrite do:
        // splitting it put the baseline 1-2 px too high with Consolas, whose
        // hhea gap is 0.171 em and whose win metrics (0.920 / 0.251) agree.
        let mut above = (ascent + leading).ceil();
        let mut below = descent.ceil();
        // The font's own full block is the final word on how tall a cell must
        // be: a cell shorter than its `█` clips it, and one with its top too
        // low clips accented capitals. Union, so a short `█` never shrinks it.
        if let Some((top, h)) = self
            .glyph('\u{2588}', false, false)
            .map(|m| (m.top, m.h as i32))
        {
            above = above.max(top as f32);
            below = below.max((h - top) as f32);
        }
        // Width rounds: less tracking error than flooring. Height ceils, as
        // xterm.js does, so the cell never ends before the glyphs do.
        let cell_w = advance.round().max(1.0) as u32;
        let cell_h = (above + below).max(1.0) as u32;
        let baseline = above.max(1.0) as u32;
        Metrics::new(cell_w, cell_h, baseline, size)
    }
}
