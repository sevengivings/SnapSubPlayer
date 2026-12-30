use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
#[serde(rename_all = "kebab-case")]
pub enum KoreanStyle {
    Polite,
    Banmal,
    StrictBanmal,
}

impl KoreanStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            KoreanStyle::Polite => "polite",
            KoreanStyle::Banmal => "banmal",
            KoreanStyle::StrictBanmal => "strict-banmal",
        }
    }

    pub fn display_ko(self) -> &'static str {
        match self {
            KoreanStyle::Polite => "존댓말",
            KoreanStyle::Banmal => "반말",
            KoreanStyle::StrictBanmal => "완전 반말",
        }
    }

    pub fn next(self) -> Self {
        match self {
            KoreanStyle::Polite => KoreanStyle::Banmal,
            KoreanStyle::Banmal => KoreanStyle::StrictBanmal,
            KoreanStyle::StrictBanmal => KoreanStyle::Polite,
        }
    }
}
