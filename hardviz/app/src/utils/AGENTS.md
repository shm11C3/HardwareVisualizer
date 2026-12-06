# Is It Really A Util?

This folder holds domain-neutral helpers only: code that would read the same
in any Tauri app, such as parsing a hex color. Being pure and easy to test
does not make code a util.

Before you add or change a file here, answer these questions about the code:

1. Does it mention a product term from `CONTEXT.md`, a setting, a command, a
   wire type, or this app's identifiers, paths, or configuration? If yes, it is
   not a util.
2. Would it still make sense, unchanged, in an unrelated app? If no, it is not
   a util.
3. Is there one owner that uses it, such as a command, a service, an adapter,
   or a model? If yes, it belongs beside that owner, even when it is pure.
4. Would a reader look for it under its domain name rather than under
   `utils`? If yes, put it there.

If any answer says it is not a util, put it with its owner: wire types under
`models/`, app infrastructure under `infrastructure/`, and presentation
conversion with its adapter (see [`hardviz/app/AGENTS.md`](../../AGENTS.md)).
When you review a change to this folder, ask the same questions about every
file it touches.
