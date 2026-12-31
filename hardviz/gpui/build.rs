//! Turns `lang/<code>/*.json` into the `Language` and `Text` enums and one
//! function per message with values in it, so that a language is added by adding
//! a folder. See `lang/README.md` for the format.

use std::{
  collections::{BTreeMap, BTreeSet},
  fmt::Write,
  fs,
  path::Path,
};

#[path = "src/text/plural.rs"]
mod plural;

/// Every key is defined here, and a missing translation shows this language.
const SOURCE: &str = "en";
const LANGUAGE_FILE: &str = "language.json";
const FORMS: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

type Strings = BTreeMap<String, String>;

struct Language {
  code: String,
  facts: Strings,
  strings: Strings,
}

fn main() {
  println!("cargo:rerun-if-changed=lang");
  println!("cargo:rerun-if-changed=build.rs");
  println!("cargo:rerun-if-changed=src/text/plural.rs");
  describe_windows_executable();
  let languages = read_languages(Path::new("lang"));
  let output = Path::new(&std::env::var("OUT_DIR").unwrap()).join("lang.rs");
  fs::write(output, generate(&languages)).unwrap();
}

/// The icon and version Explorer, Task Manager and an installer show, and the
/// DLL search rule of the shipped app (`hardviz/app/build.rs`): imports resolve
/// from System32 only, so a DLL planted beside the executable is not loaded.
fn describe_windows_executable() {
  const ICON: &str = "assets/icon.ico";
  println!("cargo:rerun-if-changed={ICON}");
  if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
    return;
  }
  println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
  tauri_winres::WindowsResource::new()
    .set("ProductName", "HardwareVisualizer")
    .set("FileDescription", "HardwareVisualizer")
    // GPUI loads the window icon from id 1.
    .set_icon_with_id(ICON, "1")
    .compile()
    .expect("compile the Windows version and icon resource");
}

fn read_languages(root: &Path) -> Vec<Language> {
  let mut languages: Vec<Language> = fs::read_dir(root)
    .unwrap()
    .map(|entry| entry.unwrap().path())
    .filter(|path| path.is_dir())
    .map(|path| read_language(&path))
    .collect();
  // The source language first, the others in a stable order.
  languages.sort_by_key(|language| (language.code != SOURCE, language.code.clone()));
  assert_eq!(languages[0].code, SOURCE, "lang/{SOURCE} is missing");
  languages
}

fn read_language(folder: &Path) -> Language {
  let mut strings = Strings::new();
  for entry in fs::read_dir(folder).unwrap() {
    let file = entry.unwrap().path();
    // Skips what a file manager or an editor leaves behind.
    let is_json = file
      .extension()
      .is_some_and(|extension| extension == "json");
    if !is_json || file.file_name().unwrap() == LANGUAGE_FILE {
      continue;
    }
    for (key, value) in read(&file) {
      let previous = strings.insert(key.clone(), value);
      assert!(
        previous.is_none(),
        "{}: {key} is defined twice",
        file.display()
      );
    }
  }
  Language {
    code: folder.file_name().unwrap().to_str().unwrap().to_owned(),
    facts: read(&folder.join(LANGUAGE_FILE)),
    strings,
  }
}

fn read(file: &Path) -> Strings {
  let text =
    fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
  serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

/// `daysAgo_few` is the form `few` of the message `daysAgo`.
fn split_form(key: &str) -> (&str, Option<&str>) {
  match key.rsplit_once('_') {
    Some((name, form)) if FORMS.contains(&form) => (name, Some(form)),
    Some(_) => panic!("{key}: only a plural form may follow an underscore"),
    None => (key, None),
  }
}

/// The names between `{{` and `}}`, in order.
fn placeholders(text: &str) -> Vec<String> {
  let mut names = Vec::new();
  for part in text.split("{{").skip(1) {
    let (name, _) = part
      .split_once("}}")
      .unwrap_or_else(|| panic!("unclosed placeholder in {text:?}"));
    if !names.iter().any(|known| known == name) {
      names.push(name.to_owned());
    }
  }
  names
}

struct Message {
  /// Arguments in the order the source text uses them, `count` first.
  arguments: Vec<String>,
  is_plural: bool,
}

fn messages(source: &Strings) -> BTreeMap<&str, Message> {
  let mut messages = BTreeMap::new();
  for (key, text) in source {
    let (name, form) = split_form(key);
    let message = messages.entry(name).or_insert(Message {
      arguments: Vec::new(),
      is_plural: form.is_some(),
    });
    assert_eq!(message.is_plural, form.is_some(), "{name}: mixes forms");
    if message.is_plural && message.arguments.is_empty() {
      message.arguments.push("count".to_owned());
    }
    for argument in placeholders(text) {
      if !message.arguments.contains(&argument) {
        message.arguments.push(argument);
      }
    }
  }
  messages
}

fn check(language: &Language, messages: &BTreeMap<&str, Message>) {
  let code = &language.code;
  for (key, text) in &language.strings {
    let (name, form) = split_form(key);
    let message = messages
      .get(name)
      .unwrap_or_else(|| panic!("lang/{code}: {key} is not in lang/{SOURCE}"));
    assert_eq!(
      message.is_plural,
      form.is_some(),
      "lang/{code}: {key}: plural form"
    );
    let used: BTreeSet<String> = placeholders(text).into_iter().collect();
    let known: BTreeSet<String> = message.arguments.iter().cloned().collect();
    // "One day left" may leave out the count.
    let may_omit = |name: &String| message.is_plural && name == "count";
    let unknown: Vec<_> = used.difference(&known).collect();
    let missing: Vec<_> = known.difference(&used).filter(|n| !may_omit(n)).collect();
    assert!(
      unknown.is_empty() && missing.is_empty(),
      "lang/{code}: {key}: unknown placeholders {unknown:?}, missing {missing:?}"
    );
  }
  let rules = plural::rules(code)
    .unwrap_or_else(|| panic!("lang/{code}: no plural rules for this language"));
  // The forms repeat well before 200 in every language.
  let mut needed: BTreeSet<&str> = (0..=200).map(|n| plural::form(&rules, n)).collect();
  needed.insert("other");
  for (name, _) in messages.iter().filter(|(_, message)| message.is_plural) {
    let has_form = |form: &str| language.strings.contains_key(&format!("{name}_{form}"));
    let missing: Vec<_> = needed.iter().filter(|form| !has_form(form)).collect();
    assert!(
      missing.is_empty() || !FORMS.iter().any(|form| has_form(form)),
      "lang/{code}: {name} is missing the plural forms {missing:?}"
    );
  }
  let untranslated: Vec<_> = messages
    .iter()
    .filter(|(name, message)| !language.has(name, message))
    .map(|(name, _)| *name)
    .collect();
  if !untranslated.is_empty() {
    println!(
      "cargo:warning=lang/{code}: {} strings are shown in English: {}",
      untranslated.len(),
      untranslated.join(", ")
    );
  }
}

impl Language {
  fn has(&self, name: &str, message: &Message) -> bool {
    if message.is_plural {
      self.strings.contains_key(&format!("{name}_other"))
    } else {
      self.strings.contains_key(name)
    }
  }

  fn fact(&self, name: &str) -> &str {
    self
      .facts
      .get(name)
      .unwrap_or_else(|| panic!("lang/{}/{LANGUAGE_FILE}: no {name:?}", self.code))
  }

  fn variant(&self) -> String {
    self.code.split('-').map(capitalized).collect()
  }
}

fn generate(languages: &[Language]) -> String {
  let source = &languages[0];
  let messages = messages(&source.strings);
  for language in languages {
    check(language, &messages);
  }
  let mut code = String::new();
  generate_languages(&mut code, languages);
  generate_texts(&mut code, languages, &messages);
  code.push_str("pub mod message {\nuse super::*;\n");
  for (name, message) in messages.iter().filter(|(_, m)| !m.arguments.is_empty()) {
    generate_message(&mut code, languages, name, message);
  }
  code.push_str("}\n");
  code
}

fn generate_languages(code: &mut String, languages: &[Language]) {
  let variants: Vec<String> = languages.iter().map(Language::variant).collect();
  writeln!(
    code,
    "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum Language {{ {} }}",
    variants.join(", ")
  )
  .unwrap();
  writeln!(code, "impl Language {{").unwrap();
  writeln!(
    code,
    "pub const ALL: &[Self] = &[{}];",
    variants
      .iter()
      .map(|v| format!("Self::{v}"))
      .collect::<Vec<_>>()
      .join(", ")
  )
  .unwrap();
  let mut method = |name: &str, value: &dyn Fn(&Language) -> String| {
    let values: Vec<String> = languages.iter().map(value).collect();
    writeln!(
      code,
      "pub fn {name}(self) -> &'static str {{ {values:?}[self as usize] }}"
    )
    .unwrap();
  };
  method("code", &|l| l.code.clone());
  method("native_name", &|l| l.fact("name").to_owned());
  method("date_pattern", &|l| l.fact("date").to_owned());
  method("short_date_pattern", &|l| l.fact("shortDate").to_owned());
  code.push_str("}\n");
}

fn generate_texts(
  code: &mut String,
  languages: &[Language],
  messages: &BTreeMap<&str, Message>,
) {
  let names: Vec<&str> = messages
    .iter()
    .filter(|(_, message)| message.arguments.is_empty())
    .map(|(name, _)| *name)
    .collect();
  let variants: Vec<String> = names.iter().map(|name| capitalized(name)).collect();
  // Windows uses every text, so an unused one is still found there.
  code.push_str("#[cfg_attr(not(windows), allow(dead_code))]\n");
  writeln!(
    code,
    "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum Text {{ {} }}",
    variants.join(", ")
  )
  .unwrap();
  writeln!(
    code,
    "pub static TEXTS: [[&str; {}]; {}] = [",
    names.len(),
    languages.len()
  )
  .unwrap();
  for language in languages {
    let texts: Vec<&String> = names
      .iter()
      .map(|name| {
        let text = language.strings.get(*name);
        text.unwrap_or_else(|| &languages[0].strings[*name])
      })
      .collect();
    writeln!(code, "{texts:?},").unwrap();
  }
  code.push_str("];\n");
}

fn generate_message(
  code: &mut String,
  languages: &[Language],
  name: &str,
  message: &Message,
) {
  let parameters: String = message
    .arguments
    .iter()
    .map(|argument| match argument.as_str() {
      "count" if message.is_plural => ", count: impl Into<i64>".to_owned(),
      _ => format!(", {}: impl std::fmt::Display", snake(argument)),
    })
    .collect();
  let function = snake(name);
  writeln!(
    code,
    "pub fn {function}(cx: &App{parameters}) -> String {{\nlet language = language(cx);"
  )
  .unwrap();
  if message.is_plural {
    code.push_str("let count: i64 = count.into();\n");
  }
  code.push_str("match language {\n");
  for language in languages {
    let translated = if language.has(name, message) {
      language
    } else {
      &languages[0]
    };
    write!(code, "Language::{} => ", language.variant()).unwrap();
    if message.is_plural {
      // The rules belong to the language the text is in.
      writeln!(
        code,
        "match plural_form(Language::{}, count) {{",
        translated.variant()
      )
      .unwrap();
      for form in FORMS.iter().filter(|form| **form != "other") {
        if let Some(text) = translated.strings.get(&format!("{name}_{form}")) {
          writeln!(code, "{form:?} => {},", format_call(text)).unwrap();
        }
      }
      let other = &translated.strings[&format!("{name}_other")];
      writeln!(code, "_ => {},\n}},", format_call(other)).unwrap();
    } else {
      writeln!(code, "{},", format_call(&translated.strings[name])).unwrap();
    }
  }
  code.push_str("}\n}\n");
}

/// `"{{days}} left"` as `format!("{days} left")`.
fn format_call(text: &str) -> String {
  let mut parts = text.split("{{");
  let escape = |plain: &str| plain.replace('{', "{{").replace('}', "}}");
  let mut format = escape(parts.next().unwrap());
  for part in parts {
    let (name, rest) = part.split_once("}}").unwrap();
    write!(format, "{{{}}}{}", snake(name), escape(rest)).unwrap();
  }
  format!("format!({format:?})")
}

fn capitalized(name: &str) -> String {
  let mut characters = name.chars();
  characters
    .next()
    .map(|first| first.to_uppercase().chain(characters).collect())
    .unwrap_or_default()
}

fn snake(name: &str) -> String {
  name.chars().fold(String::new(), |mut snake, character| {
    if character.is_uppercase() {
      snake.push('_');
    }
    snake.extend(character.to_lowercase());
    snake
  })
}
