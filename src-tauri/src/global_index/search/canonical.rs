//! Compare display names only. Never replace stored filenames, paths or IDs.
//! Probe both common normalization forms in the existing lowercase B-tree
//! and raw trigram index, including indexes built by older binaries.
use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use std::borrow::Cow;

pub(in crate::global_index) fn nfc(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        Cow::Borrowed(text)
    } else {
        ComposingNormalizerBorrowed::new_nfc().normalize(text)
    }
}

pub(in crate::global_index) fn key(text: &str) -> String {
    nfc(text).to_lowercase()
}

// Never enumerate an exponential product of per-character decompositions.
// A mixed-spelling query retains its literal form alongside NFC and NFD.
pub(in crate::global_index) fn forms(text: &str) -> Vec<Cow<'_, str>> {
    let mut keys = vec![Cow::Borrowed(text)];
    if !text.is_ascii() {
        let nfd = DecomposingNormalizerBorrowed::new_nfd().normalize(text);
        for form in [nfc(text), nfd] {
            if !keys.contains(&form) {
                keys.push(form);
            }
        }
    }
    keys
}
