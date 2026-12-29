//! UI strings. They live in `lang/<code>/`, and `build.rs` turns them into the
//! types included here, so adding a language takes no Rust.

use std::sync::OnceLock;

use gpui::App;
use intl_pluralrules::{PluralCategory, PluralRuleType, PluralRules};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use unic_langid::LanguageIdentifier;

use crate::settings::Settings;

#[allow(clippy::match_single_binding)]
mod generated {
  use super::{App, language, plural_form};

  include!(concat!(env!("OUT_DIR"), "/lang.rs"));
}

use generated::TEXTS;
pub use generated::{Language, Text, message};

impl Language {
  pub fn from_os() -> Self {
    sys_locale::get_locale()
      .and_then(|locale| Self::matching(&locale))
      .unwrap_or(Self::En)
  }

  /// The language for a tag such as `ja-JP`: the same tag if there is one, else
  /// one with the same primary language.
  fn matching(tag: &str) -> Option<Self> {
    let primary = |tag: &str| {
      let end = tag.find(['-', '_']).unwrap_or(tag.len());
      tag[..end].to_ascii_lowercase()
    };
    let all = || Self::ALL.iter().copied();
    all()
      .find(|language| language.code().eq_ignore_ascii_case(tag))
      .or_else(|| all().find(|language| primary(language.code()) == primary(tag)))
  }
}

impl Serialize for Language {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(self.code())
  }
}

/// A saved language that is no longer offered follows the OS again. Failing here
/// would make every other setting unreadable with it.
pub fn saved_language<'de, D: Deserializer<'de>>(
  deserializer: D,
) -> Result<Option<Language>, D::Error> {
  let code = Option::<String>::deserialize(deserializer)?;
  Ok(code.and_then(|code| {
    Language::ALL
      .iter()
      .copied()
      .find(|language| language.code() == code)
  }))
}

impl Text {
  pub fn in_language(self, language: Language) -> &'static str {
    TEXTS[language as usize][self as usize]
  }
}

pub fn language(cx: &App) -> Language {
  Settings::get(cx).language()
}

/// The string in the language currently chosen in Settings.
pub fn t(cx: &App, text: Text) -> &'static str {
  text.in_language(language(cx))
}

/// The CLDR plural form of `count`, for example `few` for 3 in Russian.
fn plural_form(language: Language, count: i64) -> &'static str {
  static RULES: [OnceLock<Option<PluralRules>>; Language::ALL.len()] =
    [const { OnceLock::new() }; Language::ALL.len()];
  let rules = RULES[language as usize].get_or_init(|| {
    let identifier: LanguageIdentifier = language.code().parse().ok()?;
    PluralRules::create(identifier, PluralRuleType::CARDINAL).ok()
  });
  let category = rules.as_ref().and_then(|rules| rules.select(count).ok());
  match category {
    Some(PluralCategory::ZERO) => "zero",
    Some(PluralCategory::ONE) => "one",
    Some(PluralCategory::TWO) => "two",
    Some(PluralCategory::FEW) => "few",
    Some(PluralCategory::MANY) => "many",
    Some(PluralCategory::OTHER) | None => "other",
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_os_locale_finds_its_language() {
    assert_eq!(Language::matching("ja-JP"), Some(Language::Ja));
    assert_eq!(Language::matching("RU"), Some(Language::Ru));
    assert_eq!(Language::matching("en_US"), Some(Language::En));
    assert_eq!(Language::matching("xx-YY"), None);
  }

  #[test]
  fn every_language_has_plural_rules() {
    for language in Language::ALL {
      let identifier: LanguageIdentifier = language.code().parse().unwrap();
      assert!(
        PluralRules::create(identifier, PluralRuleType::CARDINAL).is_ok(),
        "{}",
        language.code()
      );
    }
  }

  #[test]
  fn plural_forms_follow_the_language() {
    let forms = |language| [1, 3, 5, 21, 0].map(|count| plural_form(language, count));
    assert_eq!(
      forms(Language::En),
      ["one", "other", "other", "other", "other"]
    );
    assert_eq!(forms(Language::Ru), ["one", "few", "many", "one", "many"]);
    assert_eq!(forms(Language::Ja), ["other"; 5]);
  }

  #[test]
  fn a_language_that_is_gone_does_not_break_the_settings() {
    #[derive(Deserialize)]
    struct Saved(#[serde(deserialize_with = "saved_language")] Option<Language>);
    let read = |json| serde_json::from_str::<Saved>(json).unwrap().0;
    assert_eq!(read(r#""ru""#), Some(Language::Ru));
    assert_eq!(read(r#""tlh""#), None);
    assert_eq!(read("null"), None);
  }
}
