//! Embedded CC0 sound bank for Desktop Glass Folder mascots and folder reactions.
//!
//! Each voice is a pre-mastered 22.05 kHz 16-bit mono PCM WAV embedded directly in `.rdata` via
//! `include_bytes!`, so Win32 `PlaySoundW(SND_MEMORY | SND_ASYNC | SND_NODEFAULT)` can play it
//! with zero disk I/O, zero heap allocations, zero runtime synthesis CPU, and 0% idle CPU.
//! See `crates/shell/assets/sounds/CREDITS.md` for CC0 1.0 Public Domain source provenance.

use smooth_core::desktop::normalize_buddy;

const CAT_WAV: &[u8] = include_bytes!("../assets/sounds/cat.wav");
const MOCHI_WAV: &[u8] = include_bytes!("../assets/sounds/mochi.wav");
const FROG_WAV: &[u8] = include_bytes!("../assets/sounds/frog.wav");
const FOX_WAV: &[u8] = include_bytes!("../assets/sounds/fox.wav");
const GHOST_WAV: &[u8] = include_bytes!("../assets/sounds/ghost.wav");
const POP_WAV: &[u8] = include_bytes!("../assets/sounds/pop.wav");

/// Distinct sound voice for each desktop mascot preset (plus a gentle fallback pop).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuddyVoice {
    Cat,
    Mochi,
    Frog,
    Fox,
    Ghost,
    Pop,
}

impl BuddyVoice {
    /// Resolve a box's `buddy` key into its voice. Custom PNG stickers and boxes without a
    /// mascot fall back to the subtle `Pop` sound.
    pub fn from_buddy(raw: &str) -> Self {
        match normalize_buddy(raw).as_str() {
            "cat" => Self::Cat,
            "mochi" => Self::Mochi,
            "frog" => Self::Frog,
            "fox" => Self::Fox,
            "ghost" => Self::Ghost,
            _ => Self::Pop,
        }
    }
}

/// Return the embedded `'static` PCM WAV bytes for `voice`.
pub fn wav(voice: BuddyVoice) -> &'static [u8] {
    match voice {
        BuddyVoice::Cat => CAT_WAV,
        BuddyVoice::Mochi => MOCHI_WAV,
        BuddyVoice::Frog => FROG_WAV,
        BuddyVoice::Fox => FOX_WAV,
        BuddyVoice::Ghost => GHOST_WAV,
        BuddyVoice::Pop => POP_WAV,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::desktop::ALLOWED_BUDDIES;

    #[test]
    fn buddy_voice_maps_all_presets_and_fallbacks() {
        assert_eq!(BuddyVoice::from_buddy("cat"), BuddyVoice::Cat);
        assert_eq!(BuddyVoice::from_buddy(" MOCHI "), BuddyVoice::Mochi);
        assert_eq!(BuddyVoice::from_buddy("Frog"), BuddyVoice::Frog);
        assert_eq!(BuddyVoice::from_buddy("fox"), BuddyVoice::Fox);
        assert_eq!(BuddyVoice::from_buddy("ghost"), BuddyVoice::Ghost);
        assert_eq!(BuddyVoice::from_buddy(""), BuddyVoice::Pop);
        assert_eq!(BuddyVoice::from_buddy(r"file:C:\Stickers\dog.png"), BuddyVoice::Pop);
        assert_eq!(BuddyVoice::from_buddy("unknown"), BuddyVoice::Pop);
        for key in ALLOWED_BUDDIES {
            assert_ne!(BuddyVoice::from_buddy(key), BuddyVoice::Pop, "{key} must have a dedicated voice");
        }
    }

    #[test]
    fn all_embedded_wavs_have_valid_pcm_headers_click_free_edges_and_gentle_peaks() {
        let voices = [BuddyVoice::Cat, BuddyVoice::Mochi, BuddyVoice::Frog, BuddyVoice::Fox, BuddyVoice::Ghost, BuddyVoice::Pop];
        let mut total_bytes = 0usize;
        for voice in voices {
            let bytes = wav(voice);
            total_bytes += bytes.len();
            assert!(bytes.len() > 44, "{voice:?} wav must contain audio samples");
            assert_eq!(&bytes[0..4], b"RIFF", "{voice:?} RIFF header");
            assert_eq!(&bytes[8..12], b"WAVE", "{voice:?} WAVE header");
            assert_eq!(&bytes[12..16], b"fmt ", "{voice:?} fmt header");
            assert_eq!(&bytes[36..40], b"data", "{voice:?} data header");

            let pcm_fmt = u16::from_le_bytes(bytes[20..22].try_into().unwrap());
            let channels = u16::from_le_bytes(bytes[22..24].try_into().unwrap());
            let sample_rate = u32::from_le_bytes(bytes[24..28].try_into().unwrap());
            let bits = u16::from_le_bytes(bytes[34..36].try_into().unwrap());
            assert_eq!(pcm_fmt, 1, "{voice:?} must be uncompressed PCM");
            assert_eq!(channels, 1, "{voice:?} must be mono");
            assert_eq!(sample_rate, 22_050, "{voice:?} must be 22.05 kHz");
            assert_eq!(bits, 16, "{voice:?} must be 16-bit PCM");

            let riff_size = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
            let data_size = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
            assert_eq!(riff_size + 8, bytes.len(), "{voice:?} RIFF size matches buffer");
            assert_eq!(data_size + 44, bytes.len(), "{voice:?} data size matches buffer");
            assert_eq!(data_size % 2, 0, "{voice:?} 16-bit aligned");

            let samples: Vec<i16> = bytes[44..].as_chunks::<2>().0.iter().map(|&c| i16::from_le_bytes(c)).collect();
            let peak = samples.iter().map(|&s| s.unsigned_abs()).max().unwrap_or(0);
            assert!(peak > 5_000 && peak < 16_000, "{voice:?} peak {peak} should be audible yet gentle");
            assert!(samples[0].abs() < 64, "{voice:?} click-free start");
            assert!(samples[samples.len() - 1].abs() < 64, "{voice:?} click-free end");
            assert!(std::ptr::eq(bytes.as_ptr(), wav(voice).as_ptr()), "{voice:?} must return static slice");
        }
        assert!(total_bytes < 160 * 1024, "embedded sound bank should stay compact (<160 KiB), got {total_bytes}B");
    }
}
