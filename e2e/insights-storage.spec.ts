import { expect, type Page, test } from "@playwright/test";
import { BOOTSTRAP_TIMEOUT, gotoApp, navigateTo, saveCapture } from "./helpers";

/**
 * The history fixture is built relative to the clock, so it is pinned.
 */
const FIXED_TIME = new Date("2026-12-04T12:00:00Z");

const openStorageTab = async (page: Page) => {
  await gotoApp(page);
  await navigateTo(page, "insights");
  await page
    .getByRole("tab", { name: "Storage" })
    .click({ timeout: BOOTSTRAP_TIMEOUT });
  await expect(
    page.getByRole("heading", { name: "Storage Wear" }).first(),
  ).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
};

const row = (page: Page, name: string) =>
  page.getByRole("button", { name: new RegExp(name) });

test.describe("storage insight captures", () => {
  test.beforeEach(async ({ page }) => {
    await page.clock.setFixedTime(FIXED_TIME);
    // Tall enough to show the whole tab in one capture.
    await page.setViewportSize({ width: 1280, height: 1500 });
  });

  test("lists every device and opens the focus device", async ({ page }) => {
    await openStorageTab(page);

    await expect(
      page.getByText("4 devices with records in this period"),
    ).toBeVisible();
    await expect(page.getByRole("button", { expanded: true })).toHaveCount(1);
    await expect(row(page, "Fixture NVMe SSD 1TB")).toHaveAttribute(
      "aria-expanded",
      "true",
    );
    await expect(page.getByText("Media errors are present")).toBeVisible();
    await expect(page.getByText("0 → 3")).toBeVisible();
    await expect(page.getByText("Last seen")).toBeVisible();
    await expect(page.getByText("Storage Wear not reported")).toBeVisible();
    await expect(
      page.getByRole("heading", { name: "Daily writes" }),
    ).toBeVisible();
    await expect(page.getByText("Total written")).toBeVisible();

    await saveCapture(page, "insights-storage");
  });

  test("opening another device closes the open one", async ({ page }) => {
    await openStorageTab(page);

    await row(page, "Fixture SATA SSD 2TB").click();

    await expect(row(page, "Fixture SATA SSD 2TB")).toHaveAttribute(
      "aria-expanded",
      "true",
    );
    await expect(page.getByRole("button", { expanded: true })).toHaveCount(1);
    await expect(page.getByText("Media errors are present")).toBeHidden();

    await saveCapture(page, "insights-storage-other-device");
  });
});
