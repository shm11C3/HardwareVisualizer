# Is It Really A Util?

This folder holds domain-neutral helpers only: code that would read the same
in any project, such as logging, size formatting, rounding, and IP helpers.
Being pure and easy to test does not make code a util.

Before you add or change a file here, answer these questions about the code:

1. Does it mention a sensor, chip, bus, vendor, protocol, unit convention,
   register, or a product term from `CONTEXT.md`? If yes, it is not a util.
2. Would it still make sense, unchanged, in an unrelated Rust project? If no,
   it is not a util.
3. Is there one owner that uses it, such as a provider, a collector, or a
   model? If yes, it belongs beside that owner, even when it is pure.
4. Would a reader look for it under its domain name rather than under
   `utils`? If yes, put it there.

If any answer says it is not a util, put it with its owner: hardware, vendor,
and protocol knowledge goes under `hardviz/core/src/infrastructure/providers/**`,
grouped as a module folder when one provider spans several specification
documents (see [`hardviz/core/AGENTS.md`](../../AGENTS.md)). When you review a change to
this folder, ask the same questions about every file it touches.

Background: [Keep hardware knowledge out of utils](../../../../docs/agents/lessons/keep-hardware-knowledge-out-of-utils.md).
