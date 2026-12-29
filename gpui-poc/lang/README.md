# Languages

Each folder is one language, named by its tag (`en`, `ja`, `pt-BR`). To add one:

1. Copy `en/` to a folder with the new tag.
2. Fill in `language.json`: the language's own name and its date patterns
   ([strftime](https://docs.rs/chrono/latest/chrono/format/strftime/)).
3. Translate the other files. Leave out what you cannot translate: it is shown in English, and the
   build lists it.

No Rust changes are needed. The app offers the language in Settings and picks it when the OS uses it.

- `{{name}}` is replaced with a value. Every placeholder of the English text must be kept, in any
  order.
- A key ending in `_one`, `_few`, `_many` or another
  [CLDR plural form](https://www.unicode.org/cldr/charts/latest/supplemental/language_plural_rules.html)
  is one form of the same message. Use every form
  your language has, and always `_other`. `en/` has only the English ones.
- The split into files is only for reading. Keys are unique across the folder.

The build fails on a key that English does not have, on placeholders that do not match and on a
message without all of its plural forms.

Two folders for one language, such as `zh-Hans` and `zh-Hant`, both work in Settings, but when the OS
reports neither tag exactly the first one is picked.

In code, a text without placeholders is `t(cx, Text::SomeKey)`. One with placeholders is a function
whose arguments the compiler checks: `message::some_key(cx, value)`.
