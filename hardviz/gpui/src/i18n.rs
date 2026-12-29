//! UI strings. They live in `lang/<code>/`, and `build.rs` turns them into the
//! types included here, so adding a language takes no Rust.

use std::sync::OnceLock;

use gpui::App;
use intl_pluralrules::PluralRules;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{plural, settings::Settings};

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
      let primary = tag
        .split_once(['-', '_'])
        .map_or(tag, |(primary, _)| primary);
      primary.to_ascii_lowercase()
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

fn plural_form(language: Language, count: i64) -> &'static str {
  static RULES: [OnceLock<Option<PluralRules>>; Language::ALL.len()] =
    [const { OnceLock::new() }; Language::ALL.len()];
  RULES[language as usize]
    .get_or_init(|| plural::rules(language.code()))
    .as_ref()
    .map_or("other", |rules| plural::form(rules, count))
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
  fn a_regional_language_uses_the_plurals_of_its_language() {
    let form = |tag, count| plural::rules(tag).map(|rules| plural::form(&rules, count));
    assert_eq!(form("pt-BR", 1), Some("one"));
    assert_eq!(form("zh-Hant", 1), Some("other"));
    assert_eq!(form("not a tag", 1), None);
  }

  #[test]
  fn every_date_pattern_can_be_drawn() {
    for language in Language::ALL {
      for pattern in [language.date_pattern(), language.short_date_pattern()] {
        let mut items = chrono::format::StrftimeItems::new(pattern);
        let is_valid = !items.any(|item| item == chrono::format::Item::Error);
        assert!(is_valid, "{}: {pattern}", language.code());
      }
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
