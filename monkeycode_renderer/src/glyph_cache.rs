use std::collections::HashMap;

#[derive(Clone)]
pub(crate) struct CachedGlyph {
    pub(crate) width: u16,
    pub(crate) height: u16,
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) content_type: glyphon::ContentType,
    pub(crate) data: Vec<u8>,
}

pub(crate) const GLYPH_CACHE_CAPACITY: usize = 16384;

pub(crate) type GlyphCacheKey = (char, glyphon::Weight, glyphon::Style, u32);

#[derive(Default)]
pub struct GlyphCache {
    pub(crate) by_char: HashMap<GlyphCacheKey, u16>,
    pub(crate) entries: Vec<Option<CachedGlyph>>,
    pub(crate) entry_chars: Vec<GlyphCacheKey>,
    pub(crate) last_used: Vec<u64>,
    pub(crate) tick: u64,
    pub(crate) evicted_this_pass: bool,
    pub(crate) fallback_families_by_char: HashMap<char, Vec<String>>,
}
