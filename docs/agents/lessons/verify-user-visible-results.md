---
id: LRN-20260711-verify-user-visible-results
status: promoted
cause_status: confirmed
scope: screens, native UI, screenshots, charts, and transparency
trigger: a change makes a visual, interaction, layout, or native-window claim
failure_signature: code and selectors were treated as proof even though the requested rendered effect or blocking overlay had not been inspected
root_cause: validation used a lower-level signal than the user-visible claim
guardrail: docs/design-principles.md DP-09 and the interface rule require rendered verification
canonical_refs: docs/design-principles.md, .agents/rules/interface.md
verification: inspect rendered output at the relevant viewport/environment and run the focused interaction or UI test
evidence: screenshot, relevant window size, interaction result, log, and focused UI test
revalidate_when: supported window sizes or visual baseline policy changes
---

# Verify User-visible Results

For visual work, inspect the rendered output at representative desktop and
compact window sizes. For interaction failures, inspect the screen before
weakening a selector; an overlay or first-run dialog may be the real blocker.

No test compares pictures with a baseline. A passing test therefore still needs
visual inspection when the claim is about appearance.
