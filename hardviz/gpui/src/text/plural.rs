//! CLDR plural forms. Shared with `build.rs`, which checks that a language has
//! every form it needs.

use intl_pluralrules::{PluralCategory, PluralRuleType, PluralRules};
use unic_langid::LanguageIdentifier;

/// The rules for a language tag. The table holds almost only bare languages, so
/// `pt-BR` uses the rules of `pt`.
pub fn rules(tag: &str) -> Option<PluralRules> {
  let exact: LanguageIdentifier = tag.parse().ok()?;
  let bare = LanguageIdentifier::from_parts(exact.language, None, None, &[]);
  let create = |tag| PluralRules::create(tag, PluralRuleType::CARDINAL).ok();
  create(exact).or_else(|| create(bare))
}

/// The form of `count`, for example `few` for 3 in Russian.
pub fn form(rules: &PluralRules, count: i64) -> &'static str {
  match rules.select(count) {
    Ok(PluralCategory::ZERO) => "zero",
    Ok(PluralCategory::ONE) => "one",
    Ok(PluralCategory::TWO) => "two",
    Ok(PluralCategory::FEW) => "few",
    Ok(PluralCategory::MANY) => "many",
    Ok(PluralCategory::OTHER) | Err(_) => "other",
  }
}
