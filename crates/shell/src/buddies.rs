//! Embedded chibi peeking-mascot presets and custom sticker lookup for Desktop Glass Folders.

use smooth_compose::Bitmap;
use smooth_core::desktop::normalize_buddy;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const MAX_BUDDY_PX: u32 = 256;

thread_local! {
    // `Bitmap` wraps `Rc` and GPU upload state bound to the UI thread, so preset decoding stays thread-local.
    static PRESETS: RefCell<HashMap<&'static str, Option<Rc<Bitmap>>>> = RefCell::new(HashMap::new());
}

fn preset_entry(key: &str) -> Option<(&'static str, &'static [u8])> {
    match key.trim().to_ascii_lowercase().as_str() {
        "cat" => Some(("cat", include_bytes!("../assets/buddies/cat.png"))),
        "mochi" => Some(("mochi", include_bytes!("../assets/buddies/mochi.png"))),
        "frog" => Some(("frog", include_bytes!("../assets/buddies/frog.png"))),
        "fox" => Some(("fox", include_bytes!("../assets/buddies/fox.png"))),
        "ghost" => Some(("ghost", include_bytes!("../assets/buddies/ghost.png"))),
        _ => None,
    }
}

/// Lazily decode and cache one of the 5 embedded chibi presets on the calling thread.
pub fn preset(key: &str) -> Option<Rc<Bitmap>> {
    let (canonical, bytes) = preset_entry(key)?;
    PRESETS.with(|cache| {
        let mut map = cache.borrow_mut();
        map.entry(canonical).or_insert_with(|| smooth_platform::image::decode(bytes, MAX_BUDDY_PX).ok().map(|p| Bitmap::new(p.w, p.h, p.bgra))).clone()
    })
}

/// Drop cached preset bitmaps (and any attached Direct2D GPU bitmaps) before graphics/COM teardown.
pub fn clear() {
    PRESETS.with(|cache| cache.borrow_mut().clear());
}

/// Resolve an embedded preset or `"file:<path>"` custom sticker from `custom`, falling back safely to `None`.
pub fn resolve(key: &str, custom: &HashMap<String, Option<Rc<Bitmap>>>) -> Option<Rc<Bitmap>> {
    let norm = normalize_buddy(key);
    if norm.is_empty() {
        return None;
    }
    if let Some(path) = norm.strip_prefix("file:") {
        return custom.get(&norm).or_else(|| custom.get(path)).and_then(Clone::clone);
    }
    preset(&norm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::desktop::ALLOWED_BUDDIES;
    use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    fn ensure_com() {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        assert!(hr == S_OK || hr == S_FALSE || hr == RPC_E_CHANGED_MODE, "CoInitializeEx failed: {hr:?}");
    }

    #[test]
    fn embedded_presets_decode_to_transparent_192x192_bitmaps_and_cache() {
        ensure_com();
        for key in ALLOWED_BUDDIES {
            let bmp = preset(key).unwrap_or_else(|| panic!("preset {key:?} failed to decode"));
            assert_eq!((bmp.w, bmp.h), (192, 192), "{key} dimensions");
            assert_eq!(bmp.bgra.len(), 192 * 192 * 4, "{key} buffer size");

            let alpha_at = |x: usize, y: usize| bmp.bgra[(y * 192 + x) * 4 + 3];
            assert_eq!([(0, 0), (191, 0), (0, 191), (191, 191)].map(|(x, y)| alpha_at(x, y)), [0; 4], "{key} corners must be transparent");

            let opaque_count = bmp.bgra.as_chunks::<4>().0.iter().filter(|px| px[3] > 200).count();
            assert!(opaque_count > 5_000, "{key} should have substantial visible mascot pixels, got {opaque_count}");

            let bottom_paws = (0..192).filter(|&x| alpha_at(x, 191) > 200).count();
            assert!(bottom_paws > 0, "{key} paws should touch bottom edge y=191");

            let again = preset(&key.to_ascii_uppercase()).expect("case-insensitive lookup hits cache");
            assert!(Rc::ptr_eq(&bmp, &again), "{key} should reuse cached Rc<Bitmap>");
        }
        assert!(preset("").is_none());
        assert!(preset("unknown").is_none());
    }

    #[test]
    fn resolve_handles_presets_custom_files_empty_and_invalid_keys() {
        ensure_com();
        let custom_bmp = Bitmap::new(2, 2, vec![255; 16]);
        let mut custom: HashMap<String, Option<Rc<Bitmap>>> = HashMap::new();
        custom.insert(r"file:C:\Stickers\full.png".into(), Some(Rc::clone(&custom_bmp)));
        custom.insert(r"C:\Stickers\raw.png".into(), Some(Rc::clone(&custom_bmp)));
        custom.insert(r"file:C:\Stickers\broken.png".into(), None);

        let cat = resolve(" CAT ", &custom).expect("preset resolves case-insensitively");
        assert_eq!((cat.w, cat.h), (192, 192));

        let by_full = resolve(r#" FILE: "C:\Stickers\full.png" "#, &custom).expect("full file: key resolves");
        assert!(Rc::ptr_eq(&by_full, &custom_bmp));

        let by_raw = resolve(r"file:C:\Stickers\raw.png", &custom).expect("raw path key resolves");
        assert!(Rc::ptr_eq(&by_raw, &custom_bmp));

        assert!(resolve(r"file:C:\Stickers\broken.png", &custom).is_none());
        assert!(resolve(r"file:C:\Stickers\missing.png", &custom).is_none());
        assert!(resolve("", &custom).is_none());
        assert!(resolve("   ", &custom).is_none());
        assert!(resolve("file:   ", &custom).is_none());
        assert!(resolve("not-a-buddy", &custom).is_none());

        clear();
        let reloaded = preset("cat").expect("preset decodes again after clear()");
        assert_eq!((reloaded.w, reloaded.h), (192, 192));
        clear();
    }
}
