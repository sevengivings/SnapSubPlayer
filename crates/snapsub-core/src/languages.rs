#[derive(Debug, Clone, Copy)]
pub struct LanguageInfo {
    pub code: &'static str,
    pub display_name: &'static str,
    pub pack_gz: &'static str,
    pub is_cjk: bool,
}

/// Canonical mapping from TinyASR language codes to the 38 shipped `.tzf.gz` packs.
pub const LANGUAGES: &[LanguageInfo] = &[
    LanguageInfo { code: "ja", display_name: "Japanese", pack_gz: "ja.tzf.gz", is_cjk: true },
    LanguageInfo { code: "ko", display_name: "Korean", pack_gz: "ko.tzf.gz", is_cjk: false },
    LanguageInfo { code: "zh", display_name: "Chinese", pack_gz: "zh.tzf.gz", is_cjk: true },
    LanguageInfo { code: "yue", display_name: "Cantonese", pack_gz: "yue.tzf.gz", is_cjk: true },
    LanguageInfo { code: "en", display_name: "English", pack_gz: "en-ru-uk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ru", display_name: "Russian", pack_gz: "en-ru-uk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "uk", display_name: "Ukrainian", pack_gz: "en-ru-uk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "es", display_name: "Spanish", pack_gz: "en-es-it-pt.tzf.gz", is_cjk: false },
    LanguageInfo { code: "it", display_name: "Italian", pack_gz: "en-es-it-pt.tzf.gz", is_cjk: false },
    LanguageInfo { code: "pt", display_name: "Portuguese", pack_gz: "en-es-it-pt.tzf.gz", is_cjk: false },
    LanguageInfo { code: "fr", display_name: "French", pack_gz: "fr-de.tzf.gz", is_cjk: false },
    LanguageInfo { code: "de", display_name: "German", pack_gz: "fr-de.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ar", display_name: "Arabic", pack_gz: "ar.tzf.gz", is_cjk: false },
    LanguageInfo { code: "vi", display_name: "Vietnamese", pack_gz: "vi.tzf.gz", is_cjk: false },
    LanguageInfo { code: "th", display_name: "Thai", pack_gz: "th-lo.tzf.gz", is_cjk: true },
    LanguageInfo { code: "lo", display_name: "Lao", pack_gz: "th-lo.tzf.gz", is_cjk: true },
    LanguageInfo { code: "id", display_name: "Indonesian", pack_gz: "id-ms.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ms", display_name: "Malay", pack_gz: "id-ms.tzf.gz", is_cjk: false },
    LanguageInfo { code: "hi", display_name: "Hindi", pack_gz: "hi-mr-ur.tzf.gz", is_cjk: false },
    LanguageInfo { code: "mr", display_name: "Marathi", pack_gz: "hi-mr-ur.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ur", display_name: "Urdu", pack_gz: "hi-mr-ur.tzf.gz", is_cjk: false },
    LanguageInfo { code: "tr", display_name: "Turkish", pack_gz: "tr-az.tzf.gz", is_cjk: false },
    LanguageInfo { code: "az", display_name: "Azerbaijani", pack_gz: "tr-az.tzf.gz", is_cjk: false },
    LanguageInfo { code: "pl", display_name: "Polish", pack_gz: "pl-cs-sk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "cs", display_name: "Czech", pack_gz: "pl-cs-sk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "sk", display_name: "Slovak", pack_gz: "pl-cs-sk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "nl", display_name: "Dutch", pack_gz: "nl-sv-no-da-is-af.tzf.gz", is_cjk: false },
    LanguageInfo { code: "sv", display_name: "Swedish", pack_gz: "nl-sv-no-da-is-af.tzf.gz", is_cjk: false },
    LanguageInfo { code: "no", display_name: "Norwegian", pack_gz: "nl-sv-no-da-is-af.tzf.gz", is_cjk: false },
    LanguageInfo { code: "da", display_name: "Danish", pack_gz: "nl-sv-no-da-is-af.tzf.gz", is_cjk: false },
    LanguageInfo { code: "is", display_name: "Icelandic", pack_gz: "nl-sv-no-da-is-af.tzf.gz", is_cjk: false },
    LanguageInfo { code: "af", display_name: "Afrikaans", pack_gz: "nl-sv-no-da-is-af.tzf.gz", is_cjk: false },
    LanguageInfo { code: "hu", display_name: "Hungarian", pack_gz: "hu-fi-et.tzf.gz", is_cjk: false },
    LanguageInfo { code: "fi", display_name: "Finnish", pack_gz: "hu-fi-et.tzf.gz", is_cjk: false },
    LanguageInfo { code: "et", display_name: "Estonian", pack_gz: "hu-fi-et.tzf.gz", is_cjk: false },
    LanguageInfo { code: "el", display_name: "Greek", pack_gz: "el.tzf.gz", is_cjk: false },
    LanguageInfo { code: "he", display_name: "Hebrew", pack_gz: "he.tzf.gz", is_cjk: false },
    LanguageInfo { code: "fa", display_name: "Persian", pack_gz: "fa.tzf.gz", is_cjk: false },
    LanguageInfo { code: "bn", display_name: "Bengali", pack_gz: "bn.tzf.gz", is_cjk: false },
    LanguageInfo { code: "gu", display_name: "Gujarati", pack_gz: "gu-bn-pa-si-or-as.tzf.gz", is_cjk: false },
    LanguageInfo { code: "pa", display_name: "Punjabi", pack_gz: "gu-bn-pa-si-or-as.tzf.gz", is_cjk: false },
    LanguageInfo { code: "si", display_name: "Sinhala", pack_gz: "gu-bn-pa-si-or-as.tzf.gz", is_cjk: false },
    LanguageInfo { code: "or", display_name: "Odia", pack_gz: "gu-bn-pa-si-or-as.tzf.gz", is_cjk: false },
    LanguageInfo { code: "as", display_name: "Assamese", pack_gz: "gu-bn-pa-si-or-as.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ta", display_name: "Tamil", pack_gz: "ta-te-kn-ml.tzf.gz", is_cjk: false },
    LanguageInfo { code: "te", display_name: "Telugu", pack_gz: "ta-te-kn-ml.tzf.gz", is_cjk: false },
    LanguageInfo { code: "kn", display_name: "Kannada", pack_gz: "ta-te-kn-ml.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ml", display_name: "Malayalam", pack_gz: "ta-te-kn-ml.tzf.gz", is_cjk: false },
    LanguageInfo { code: "bg", display_name: "Bulgarian", pack_gz: "bg-sr-hr-bs-sl-mk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "sr", display_name: "Serbian", pack_gz: "bg-sr-hr-bs-sl-mk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "hr", display_name: "Croatian", pack_gz: "bg-sr-hr-bs-sl-mk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "bs", display_name: "Bosnian", pack_gz: "bg-sr-hr-bs-sl-mk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "sl", display_name: "Slovenian", pack_gz: "bg-sr-hr-bs-sl-mk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "mk", display_name: "Macedonian", pack_gz: "bg-sr-hr-bs-sl-mk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ro", display_name: "Romanian", pack_gz: "ro-sq.tzf.gz", is_cjk: false },
    LanguageInfo { code: "sq", display_name: "Albanian", pack_gz: "ro-sq.tzf.gz", is_cjk: false },
    LanguageInfo { code: "lt", display_name: "Lithuanian", pack_gz: "lt-lv.tzf.gz", is_cjk: false },
    LanguageInfo { code: "lv", display_name: "Latvian", pack_gz: "lt-lv.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ka", display_name: "Georgian", pack_gz: "ka-hy.tzf.gz", is_cjk: false },
    LanguageInfo { code: "hy", display_name: "Armenian", pack_gz: "ka-hy.tzf.gz", is_cjk: false },
    LanguageInfo { code: "kk", display_name: "Kazakh", pack_gz: "kk-ky.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ky", display_name: "Kyrgyz", pack_gz: "kk-ky.tzf.gz", is_cjk: false },
    LanguageInfo { code: "tt", display_name: "Tatar", pack_gz: "tt-ba.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ba", display_name: "Bashkir", pack_gz: "tt-ba.tzf.gz", is_cjk: false },
    LanguageInfo { code: "be", display_name: "Belarusian", pack_gz: "be.tzf.gz", is_cjk: false },
    LanguageInfo { code: "am", display_name: "Amharic", pack_gz: "am.tzf.gz", is_cjk: false },
    LanguageInfo { code: "km", display_name: "Khmer", pack_gz: "en-km.tzf.gz", is_cjk: true },
    LanguageInfo { code: "my", display_name: "Burmese", pack_gz: "my.tzf.gz", is_cjk: true },
    LanguageInfo { code: "mn", display_name: "Mongolian", pack_gz: "mn.tzf.gz", is_cjk: false },
    LanguageInfo { code: "tg", display_name: "Tajik", pack_gz: "tg.tzf.gz", is_cjk: false },
    LanguageInfo { code: "tk", display_name: "Turkmen", pack_gz: "tk.tzf.gz", is_cjk: false },
    LanguageInfo { code: "uz", display_name: "Uzbek", pack_gz: "uz.tzf.gz", is_cjk: false },
    LanguageInfo { code: "ku", display_name: "Kurdish", pack_gz: "ku.tzf.gz", is_cjk: false },
];

pub fn normalize_lang_code(input: &str) -> Option<&'static str> {
    let lower = input.trim().to_ascii_lowercase();
    let alias = match lower.as_str() {
        "japanese" | "jp" | "jpn" => "ja",
        "korean" | "kr" | "kor" => "ko",
        "english" | "eng" => "en",
        "chinese" | "cmn" | "zho" | "zh-cn" | "zh-tw" | "zh-hans" | "zh-hant" => "zh",
        "cantonese" => "yue",
        "russian" | "rus" => "ru",
        "ukrainian" | "ukr" => "uk",
        "spanish" | "spa" => "es",
        "italian" | "ita" => "it",
        "portuguese" | "por" => "pt",
        "french" | "fra" => "fr",
        "german" | "deu" => "de",
        "arabic" | "ara" => "ar",
        "vietnamese" | "vie" => "vi",
        "thai" | "tha" => "th",
        "indonesian" | "ind" => "id",
        "nb" | "nn" => "no",
        other => other,
    };

    LANGUAGES.iter().find(|l| l.code == alias).map(|l| l.code)
}

pub fn lang_info(code: &str) -> Option<&'static LanguageInfo> {
    let norm = normalize_lang_code(code)?;
    LANGUAGES.iter().find(|l| l.code == norm)
}

pub fn pack_for_lang(code: &str) -> Option<&'static str> {
    lang_info(code).map(|l| l.pack_gz)
}

pub fn is_cjk_lang(code: &str) -> bool {
    lang_info(code).is_some_and(|l| l.is_cjk)
}

pub fn language_display_name(code: &str) -> &'static str {
    lang_info(code).map_or("Unknown", |l| l.display_name)
}

pub fn all_supported_languages() -> &'static [LanguageInfo] {
    LANGUAGES
}

pub fn lid_candidate_codes() -> Vec<&'static str> {
    LANGUAGES.iter().map(|l| l.code).collect()
}

/// Convert a language code into the exact sub-code TinyASR expects when opening a model.
pub fn tinyasr_code_for(code: &str) -> String {
    match code.trim().to_ascii_lowercase().as_str() {
        "nb" => "no-nb".to_string(),
        "nn" => "no-nn".to_string(),
        "ku" => "ku-Kurmanji".to_string(),
        other => normalize_lang_code(other).unwrap_or(other).to_string(),
    }
}

/// Return uncompressed `.tzf` filename corresponding to a `.tzf.gz` pack name.
pub fn tzf_filename(pack_gz: &str) -> String {
    pack_gz.strip_suffix(".gz").unwrap_or(pack_gz).to_string()
}

/// Return list of all unique `.tzf.gz` pack names (excluding aliases).
#[allow(dead_code)]
pub fn unique_packs() -> Vec<&'static str> {
    let mut packs: Vec<&'static str> = Vec::new();
    for info in LANGUAGES {
        if !packs.contains(&info.pack_gz) {
            packs.push(info.pack_gz);
        }
    }
    // Include alternate packs shipped in TelegramMessenger/TinyASR for visibility
    for extra in ["en-fa.tzf.gz"] {
        if !packs.contains(&extra) {
            packs.push(extra);
        }
    }
    packs.sort_unstable();
    packs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_languages_and_aliases() {
        assert_eq!(pack_for_lang("ja"), Some("ja.tzf.gz"));
        assert_eq!(pack_for_lang("Japanese"), Some("ja.tzf.gz"));
        assert_eq!(pack_for_lang("en"), Some("en-ru-uk.tzf.gz"));
        assert_eq!(pack_for_lang("ru"), Some("en-ru-uk.tzf.gz"));
        assert_eq!(pack_for_lang("fr"), Some("fr-de.tzf.gz"));
        assert_eq!(pack_for_lang("de"), Some("fr-de.tzf.gz"));
        assert_eq!(pack_for_lang("ko"), Some("ko.tzf.gz"));
        assert_eq!(pack_for_lang("zh-CN"), Some("zh.tzf.gz"));
        assert!(is_cjk_lang("ja"));
        assert!(is_cjk_lang("zh"));
        assert!(!is_cjk_lang("en"));
        assert!(!is_cjk_lang("ko"));
    }

    #[test]
    fn maps_tzf_filename() {
        assert_eq!(tzf_filename("ja.tzf.gz"), "ja.tzf");
        assert_eq!(tzf_filename("en-ru-uk.tzf.gz"), "en-ru-uk.tzf");
    }
}
