//! The `productAnalytics` section of `settings.json`.

use serde::{Deserialize, Serialize};

/// Analytics Consent version. From version 2 consent covers the public
/// contract's Data Categories, so it rises only when a category is added or
/// made finer, or the never-sent list or flag storage rules change. A bump
/// asks granted installations again (ADR 0028).
pub const CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION: u32 = 3;
const SEED_BYTES: usize = 32;
pub const UTC_DAY_FORMAT: &str = "%Y-%m-%d";
pub const UTC_MONTH_FORMAT: &str = "%Y-%m";

/// Analytics Consent state persisted in `settings.json` (ADR 0028).
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum ProductAnalyticsConsent {
  #[default]
  Undecided,
  Granted,
  Declined,
}

/// The choice a user makes on the consent dialog or the Settings switch.
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProductAnalyticsDecision {
  Granted,
  Declined,
}

/// App-owned `productAnalytics` section. One section so that a grant or a
/// withdrawal is one atomic write: a partial write could otherwise leave a
/// seed without consent or consent without a seed.
///
/// The seed, Consent Cohort, and reported day/month exist only while
/// consent is granted, and never reach the frontend.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ProductAnalyticsSettings {
  pub consent: ProductAnalyticsConsent,
  /// The contract version the user saw when they decided.
  pub consent_version: u32,
  /// 32 random bytes as lowercase hex; Installation Tokens derive from it.
  pub seed: Option<String>,
  /// The UTC month (`YYYY-MM`) of the grant.
  pub cohort_month: Option<String>,
  /// The UTC day (`YYYY-MM-DD`) whose State Flags were last sealed.
  pub reported_day: Option<String>,
  /// The UTC month (`YYYY-MM`) whose month token was last sealed.
  pub reported_month: Option<String>,
}

/// The section a decision leads to, or `None` when it changes nothing.
///
/// A grant from `undecided` or `declined` starts a new seed and Consent
/// Cohort, so the installation counts as new. A grant while already
/// granted at an older contract version is a renewal: the installation did
/// not change, only what it shares, so the seed, cohort, and reported
/// periods are kept. A decline clears everything but the version.
pub fn transition<G>(
  current: &ProductAnalyticsSettings,
  decision: ProductAnalyticsDecision,
  today: chrono::NaiveDate,
  generate_seed: G,
) -> Result<Option<ProductAnalyticsSettings>, String>
where
  G: FnOnce() -> Result<String, String>,
{
  use ProductAnalyticsConsent as Consent;
  use ProductAnalyticsDecision as Decision;

  let at_current_version =
    current.consent_version >= CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION;
  match (decision, current.consent) {
    (Decision::Granted, Consent::Granted) if at_current_version => Ok(None),
    (Decision::Declined, Consent::Declined) if at_current_version => Ok(None),
    (Decision::Granted, Consent::Granted) => Ok(Some(ProductAnalyticsSettings {
      consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
      ..current.clone()
    })),
    (Decision::Granted, Consent::Undecided | Consent::Declined) => {
      Ok(Some(ProductAnalyticsSettings {
        consent: Consent::Granted,
        consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
        seed: Some(generate_seed()?),
        cohort_month: Some(today.format(UTC_MONTH_FORMAT).to_string()),
        reported_day: None,
        reported_month: None,
      }))
    }
    (Decision::Declined, _) => Ok(Some(ProductAnalyticsSettings {
      consent: Consent::Declined,
      consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
      ..ProductAnalyticsSettings::default()
    })),
  }
}

pub fn generate_seed() -> Result<String, String> {
  let mut seed = [0u8; SEED_BYTES];
  getrandom::fill(&mut seed)
    .map_err(|e| format!("Failed to generate product analytics seed: {e}"))?;
  Ok(seed.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Recovers a persisted section that no transition could have written.
///
/// A granted section with any invalid value recovers to `undecided`, never
/// to a partially granted state: tokens need the seed, every batch needs
/// the cohort, and a lost reported day would re-send a day's flags.
pub fn normalize(section: &mut ProductAnalyticsSettings) {
  use ProductAnalyticsConsent as Consent;

  *section = match section.consent {
    Consent::Undecided => ProductAnalyticsSettings::default(),
    Consent::Declined => ProductAnalyticsSettings {
      consent: Consent::Declined,
      consent_version: section.consent_version,
      ..ProductAnalyticsSettings::default()
    },
    Consent::Granted if is_valid_granted_section(section) => return,
    Consent::Granted => ProductAnalyticsSettings::default(),
  };
}

fn is_valid_granted_section(section: &ProductAnalyticsSettings) -> bool {
  section.consent_version > 0
    && section.seed.as_deref().is_some_and(is_valid_seed)
    && section.cohort_month.as_deref().is_some_and(is_utc_month)
    && section.reported_day.as_deref().is_none_or(is_utc_day)
    && section.reported_month.as_deref().is_none_or(is_utc_month)
}

pub fn is_valid_seed(seed: &str) -> bool {
  seed.len() == SEED_BYTES * 2
    && seed
      .bytes()
      .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn is_utc_day(value: &str) -> bool {
  chrono::NaiveDate::parse_from_str(value, UTC_DAY_FORMAT)
    .is_ok_and(|day| day.format(UTC_DAY_FORMAT).to_string() == value)
}

fn is_utc_month(value: &str) -> bool {
  is_utc_day(&format!("{value}-01"))
}
