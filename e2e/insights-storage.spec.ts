import { expect, type Page, test } from "@playwright/test";
import {
  BOOTSTRAP_TIMEOUT,
  capturePath,
  gotoApp,
  navigateTo,
  saveCapture,
} from "./helpers";

/**
 * The history fixture is built relative to the clock, so it is pinned.
 */
const FIXED_TIME = new Date("2026-12-04T12:00:00Z");

const openStorageTab = async (page: Page, path = "/") => {
  await gotoApp(page, { path });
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
    // The NVMe drive's wear did not move over the last 30 days: no line.
    await expect(
      page.getByTestId("storage-wear-projection-legend"),
    ).toHaveCount(0);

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
    // Its wear rose three weeks ago, so the trend continues past today.
    await expect(
      page.getByTestId("storage-wear-projection-legend"),
    ).toBeVisible();

    await saveCapture(page, "insights-storage-other-device");
  });
});

const capacitySection = (page: Page) =>
  page.getByTestId("volume-capacity-section");

test.describe("storage insight volume capacity", () => {
  test.beforeEach(async ({ page }) => {
    await page.clock.setFixedTime(FIXED_TIME);
    await page.setViewportSize({ width: 1280, height: 900 });
  });

  test("charts each volume's used space over its own period", async ({
    page,
  }) => {
    await openStorageTab(page);
    const section = capacitySection(page);
    await section.scrollIntoViewIfNeeded();

    await expect(section.getByTestId("volume-capacity-card")).toHaveCount(3);
    await expect(section.getByRole("heading", { name: /^C:\\/ })).toBeVisible();
    // The backup volume was last mounted 12 days ago and keeps its history.
    await expect(section.getByRole("heading", { name: /^E:\\/ })).toContainText(
      "Last recorded",
    );
    await expect(section.getByText(/of 1\.0 TB used \(\d+%\)/)).toBeVisible();
    await page.waitForTimeout(600);
    await section.screenshot({
      path: capturePath("insights-storage-capacity"),
    });

    await section.getByTestId("volume-capacity-period-select").click();
    await page.getByRole("option", { name: "24 Hours" }).click();
    // The backup volume has no sample in the last 24 hours.
    await expect(section.getByTestId("volume-capacity-card")).toHaveCount(2);

    await section.getByTestId("volume-capacity-period-select").click();
    await page.getByRole("option", { name: "1 Year" }).click();
    await expect(section.getByTestId("volume-capacity-card")).toHaveCount(3);
    // The trend window is the same on every period.
    await expect(
      section.getByTestId("volume-capacity-projection-legend"),
    ).toHaveCount(2);
    await page.waitForTimeout(600);
    await section.screenshot({
      path: capturePath("insights-storage-capacity-1y"),
    });
  });

  test("says capacity history needs the native database", async ({ page }) => {
    await openStorageTab(
      page,
      "/?databaseConversion=sqliteAuthoritative&databaseConversionPromptDismissed=1",
    );
    const notice = page.getByTestId("volume-capacity-needs-native-database");

    await expect(notice).toContainText(
      "Volume capacity history is recorded only in the native database.",
    );
    await expect(
      notice.getByRole("button", { name: "Convert in Settings" }),
    ).toBeVisible();
  });
});
