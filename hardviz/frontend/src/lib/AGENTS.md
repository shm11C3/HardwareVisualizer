# Is It Really A Util?

`lib/` is the frontend's shared foundation layer: framework-agnostic helpers
and Tauri wrappers that any feature could use, such as `cn`, byte and
duration formatting, and array helpers. Being pure and easy to test does not
make code a util.

Before you add or change a file here, answer these questions about the code:

1. Does it mention a product term from `CONTEXT.md`, a command answer's
   shape, a setting, or one feature's data? If yes, it is not a util.
2. Would it still make sense, unchanged, in an unrelated frontend? If no, it
   is not a util.
3. Is one feature its only user? If yes, it belongs in that feature, even
   when it is pure. Code that a shared hook or component also uses cannot
   live in a feature, because those layers never import one.
4. Would a reader look for it under its domain name rather than under `lib`?
   If yes, put it there.

If any answer says it is not a util, put it with its owner. Domain logic that
several features, shared hooks or components, or the app layer share goes in
`src/model/`. In a feature,
domain logic goes in `model/`, a function that only calls a command for a
hook goes in `hooks/`, and a feature's `utils/` is only for helpers that pass
these questions too (see
[`docs/design/frontend-architecture.md`](../../../../docs/design/frontend-architecture.md)).
When you review a change to `lib/` or to any `utils/` folder, ask the same
questions about every file it touches.
