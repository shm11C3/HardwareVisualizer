import { expect, type Page, test } from "@playwright/test";
import { gotoApp, navigateTo, saveCapture } from "./helpers";

/** The Settings entry that deletes the SQLite copy a conversion left (#2195). */
const open = async (page: Page, path: string) => {
  await gotoApp(page, { path });
  await navigateTo(page, "settings");
};
const heading = (page: Page) =>
  page.getByRole("heading", { name: "Old Database Copy" });

test("is absent without a copy", async ({ page }) => {
  await open(page, "/");
  await expect(
    page.getByRole("heading", { name: "Hardware Archive Retention Period" }),
  ).toBeVisible();
  await expect(heading(page)).toHaveCount(0);
});

test("removes the copy after a confirmation, then disappears", async ({
  page,
}) => {
  await open(page, "/?sqliteRecoveryCopy=present");
  await heading(page).scrollIntoViewIfNeeded();
  await expect(page.getByText("Size: 1.2 GB")).toBeVisible();
  await expect(page.getByText("Last used: September 13, 2026")).toBeVisible();
  await saveCapture(page, "sqlite-recovery-copy");

  await page.getByRole("button", { name: "Remove Old Copy" }).click();
  const dialog = page.getByRole("alertdialog");
  // The safe choice has focus, so Enter does not delete.
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
  await saveCapture(page, "sqlite-recovery-copy-confirm");
  await page.setViewportSize({ width: 520, height: 800 });
  await saveCapture(page, "sqlite-recovery-copy-confirm-narrow");

  await dialog.getByRole("button", { name: "Remove" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(heading(page)).toHaveCount(0);
});

test("keeps the entry and says why when the removal fails", async ({
  page,
}) => {
  await open(page, "/?sqliteRecoveryCopy=refused");
  await page.getByRole("button", { name: "Remove Old Copy" }).click();
  const dialog = page.getByRole("alertdialog");
  await dialog.getByRole("button", { name: "Remove" }).click();

  await expect(dialog.getByText("could not be removed")).toBeVisible();
  await page.setViewportSize({ width: 520, height: 800 });
  await saveCapture(page, "sqlite-recovery-copy-failed-narrow");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(heading(page)).toBeVisible();
});
