import { expect, type Page, test } from "@playwright/test";
import { BOOTSTRAP_TIMEOUT, gotoApp, navigateTo, saveCapture } from "./helpers";

/**
 * Hardware Changes (#2543 slice 1). The mocked records are built relative to
 * the clock, so it is pinned: today is 2026-01-15, and
 * `?hardwareChanges=recorded` seeds 2025-12-06 (case), 2026-01-03 (fans) and
 * 2026-01-15 (CPU cooler + thermal paste).
 */
const FIXED_TIME = new Date("2026-01-15T12:00:00Z");

const openCoolingTab = async (page: Page, path = "/") => {
  await gotoApp(page, { path });
  await navigateTo(page, "insights");
  const coolingTab = page.getByRole("tab", { name: "Cooling" });
  await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
  await coolingTab.click();
  await expect(page.getByTestId("cooling-temperature-lane")).toBeVisible();
};

const choosePeriod = async (page: Page, name: string) => {
  await page.getByTestId("cooling-period-select").click();
  await page.getByRole("option", { name }).click();
};

const marker = (page: Page, date: string) =>
  page
    .getByTestId("cooling-temperature-lane")
    .locator(`[data-testid="hardware-change-marker"][data-date="${date}"]`);

/** Where a lane draws its Hardware Change lines on screen, left to right. */
const markerLineXs = (page: Page, lane: string) =>
  page
    .getByTestId(lane)
    .locator(".recharts-reference-line-line")
    .evaluateAll((lines) =>
      lines
        // The temperature lane's baseline is a reference line too, but a
        // horizontal one.
        .filter((line) => line.getAttribute("x1") === line.getAttribute("x2"))
        .map((line) => line.getBoundingClientRect().left)
        .sort((a, b) => a - b),
    );

const dialog = (page: Page) => page.getByTestId("hardware-change-dialog");

test.describe("cooling hardware changes", () => {
  test.beforeEach(async ({ page }) => {
    await page.clock.setFixedTime(FIXED_TIME);
    await page.setViewportSize({ width: 1280, height: 1100 });
  });

  test("records a hardware change and marks it on the timeline", async ({
    page,
  }) => {
    await openCoolingTab(page);
    await expect(page.getByTestId("hardware-change-marker")).toHaveCount(0);

    await page.getByTestId("hardware-change-record-button").click();
    await expect(dialog(page)).toBeVisible();
    await expect(
      dialog(page).getByRole("heading", { name: "Record a hardware change" }),
    ).toBeVisible();
    // Today is the default, and nothing can be saved without a part.
    await expect(page.getByTestId("hardware-change-date")).toHaveValue(
      "2026-01-15",
    );
    await expect(
      dialog(page).getByRole("button", { name: "Save" }),
    ).toBeDisabled();

    await page.getByTestId("hardware-change-date").fill("2026-01-10");
    await page.getByTestId("hardware-change-part-cooler").click();
    await page.getByTestId("hardware-change-part-thermalPaste").click();
    await page
      .getByTestId("hardware-change-note")
      .fill("Replaced the stock cooler with a 240 mm AIO");
    await saveCapture(page, "insights-cooling-hardware-change-record");

    await dialog(page).getByRole("button", { name: "Save" }).click();
    await expect(dialog(page)).toBeHidden();

    await choosePeriod(page, "30 Days");
    await expect(marker(page, "2026-01-10")).toBeVisible();
    await expect(marker(page, "2026-01-10")).toHaveAttribute(
      "aria-label",
      /CPU cooler, Thermal paste/,
    );
  });

  test("marks every recorded change inside the period", async ({ page }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");

    // The default 24h view reaches only today's record.
    await expect(marker(page, "2026-01-15")).toBeVisible();
    await expect(marker(page, "2026-01-03")).toHaveCount(0);
    await saveCapture(page, "insights-cooling-hardware-change-markers-24h");

    await choosePeriod(page, "30 Days");
    await expect(marker(page, "2026-01-15")).toBeVisible();
    await expect(marker(page, "2026-01-03")).toBeVisible();
    await expect(marker(page, "2025-12-06")).toHaveCount(0);
    await saveCapture(page, "insights-cooling-hardware-change-markers");

    await choosePeriod(page, "90 Days");
    await expect(marker(page, "2025-12-06")).toBeVisible();
  });

  test("a change is marked at the same place in every lane", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");
    // Both routes: daily rows with the load lane's stacked bars, then archive
    // rows where every lane draws lines.
    for (const period of ["90 Days", "30 Days"]) {
      await choosePeriod(page, period);
      await expect(marker(page, "2026-01-15")).toBeVisible();

      const temperature = await markerLineXs(page, "cooling-temperature-lane");
      expect(temperature.length, period).toBeGreaterThan(1);
      for (const lane of [
        "cooling-load-lane",
        "cooling-power-lane",
        "cooling-fan-lane",
      ]) {
        const xs = await markerLineXs(page, lane);
        expect(xs.length, `${period} ${lane}`).toBe(temperature.length);
        for (const [index, x] of xs.entries()) {
          expect(x, `${period} ${lane}`).toBeCloseTo(temperature[index], 0);
        }
      }
    }
  });

  test("a second record on the same day adds to the first", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");

    await page.getByTestId("hardware-change-record-button").click();
    await page.getByTestId("hardware-change-date").fill("2026-01-03");

    await expect(page.getByTestId("hardware-change-date-info")).toContainText(
      "the parts you select are added to it",
    );
    // The recorded part stays selected and cannot be taken away here.
    await expect(page.getByTestId("hardware-change-part-fan")).toBeChecked();
    await expect(page.getByTestId("hardware-change-part-fan")).toBeDisabled();
    await expect(page.getByTestId("hardware-change-note")).toHaveValue(
      "Added two intake fans",
    );

    await page.getByTestId("hardware-change-part-case").click();
    await saveCapture(page, "insights-cooling-hardware-change-same-day");
    await dialog(page).getByRole("button", { name: "Save" }).click();
    await expect(dialog(page)).toBeHidden();

    await choosePeriod(page, "30 Days");
    await expect(marker(page, "2026-01-03")).toHaveAttribute(
      "aria-label",
      /Fans, Case/,
    );
  });

  test("an edit cannot move a record onto another record's date", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");
    await choosePeriod(page, "30 Days");

    await marker(page, "2026-01-03").click();
    await expect(
      dialog(page).getByRole("heading", { name: "Edit hardware change" }),
    ).toBeVisible();
    await expect(page.getByTestId("hardware-change-date")).toHaveValue(
      "2026-01-03",
    );

    await page.getByTestId("hardware-change-date").fill("2026-01-15");
    await expect(page.getByTestId("hardware-change-date-error")).toContainText(
      "already has a record",
    );
    await expect(
      dialog(page).getByRole("button", { name: "Save" }),
    ).toBeDisabled();
    await saveCapture(page, "insights-cooling-hardware-change-date-taken");

    await page.getByTestId("hardware-change-date").fill("2026-01-04");
    await expect(page.getByTestId("hardware-change-date-error")).toHaveCount(0);
    await dialog(page).getByRole("button", { name: "Save" }).click();
    await expect(dialog(page)).toBeHidden();
    await expect(marker(page, "2026-01-04")).toBeVisible();
    await expect(marker(page, "2026-01-03")).toHaveCount(0);
  });

  test("deleting a record asks first and removes its marker", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");
    await choosePeriod(page, "30 Days");

    await marker(page, "2026-01-03").click();
    await dialog(page)
      .getByRole("button", { name: "Delete this record" })
      .click();
    await expect(
      page.getByTestId("hardware-change-delete-confirm"),
    ).toBeVisible();
    await dialog(page)
      .getByRole("button", { name: "Delete", exact: true })
      .click();

    await expect(dialog(page)).toBeHidden();
    await expect(marker(page, "2026-01-03")).toHaveCount(0);
    await expect(marker(page, "2026-01-15")).toBeVisible();
  });

  test("recording needs the native database", async ({ page }) => {
    // The conversion prompt would cover the shell; this capture is about
    // the Cooling view behind it.
    await openCoolingTab(
      page,
      "/?databaseConversion=sqliteAuthoritative&databaseConversionPromptDismissed=1",
    );

    await expect(
      page.getByTestId("hardware-change-needs-native-database"),
    ).toBeVisible();
    await expect(page.getByTestId("hardware-change-record-button")).toHaveCount(
      0,
    );
    await saveCapture(page, "insights-cooling-hardware-change-needs-native");
  });
});
