// Only for the trial on disposable machines: answers the dialogs as a user would, in
// this order, and notes every click in the title of the window.
const LABELS = [
  "Convert Now",
  "Keep Current Setting",
  "Done",
  "Update Now",
  "Don't share",
  "Hide for this session",
  "Dismiss",
  "Hide",
];
window.setInterval(() => {
  const buttons = [
    ...document.querySelectorAll<HTMLElement>(
      "[role=alertdialog] button, [role=dialog] button, [role=menuitem]",
    ),
  ].filter((button) => !(button as HTMLButtonElement).disabled);
  for (const label of LABELS) {
    const button = buttons.find((one) => one.textContent?.trim() === label);
    if (!button) continue;
    document.title += ` ${label}`;
    if (button.getAttribute("aria-haspopup") === "menu") {
      button.dispatchEvent(
        new PointerEvent("pointerdown", { bubbles: true, button: 0 }),
      );
    } else button.click();
    return;
  }
}, 3000);

export {};
