import { expect, test } from "@playwright/test";
import { BOOTSTRAP_TIMEOUT, gotoApp, navigateTo, saveCapture } from "./helpers";

/**
 * Renders the #2136 native database conversion section
 * (`DatabaseConversionSettings`, mounted in the Settings screen's Insights
 * block) at every lifecycle state the mock's `?databaseConversion=`
 * scenario selects - see `installTauriMocks.ts` for what each scenario
 * does. Captured at the suite's default desktop viewport (1280x800) and
 * the narrowest viewport already used elsewhere in this harness
 * (520x800, matching `performance.spec.ts`'s compact capture).
 */
const NARROW_VIEWPORT = { width: 520, height: 800 };

/**
 * Opens Settings, where `DatabaseConversionSettings` lives. The app-root
 * reminder also covers the app after a failed attempt, so `answerReminder`
 * puts it off first.
 */
const gotoSettings = async (
  page: import("@playwright/test").Page,
  path: string,
  { answerReminder = false } = {},
) => {
  await gotoApp(page, { path });
  if (answerReminder) {
    const reminder = page.getByRole("alertdialog");
    await reminder.getByRole("button", { name: "Later" }).click();
    await expect(reminder).toHaveCount(0);
  }
  await navigateTo(page, "settings");
};

test.describe("database conversion captures", () => {
  test("hidden when this build does not support conversion", async ({
    page,
  }) => {
    await gotoSettings(page, "/");

    await expect(
      page.getByRole("heading", { name: "Native Database" }),
    ).toHaveCount(0);

    await saveCapture(page, "database-conversion-not-supported");
  });

  test("retrying a failed conversion shows Converting progress", async ({
    page,
  }) => {
    await gotoSettings(page, "/?databaseConversion=actionRequired", {
      answerReminder: true,
    });

    await page.getByRole("button", { name: "Try Again" }).click();

    await expect(page.getByText(/Converting…/)).toBeVisible({
      timeout: BOOTSTRAP_TIMEOUT,
    });
    await expect(page.getByRole("button", { name: "Cancel" })).toBeVisible();
    await expect
      .poll(() =>
        page.evaluate(
          () =>
            window.__E2E__?.getInvokeCount("start_database_conversion") ?? 0,
        ),
      )
      .toBe(1);
  });

  test("shows step progress and Cancel while a fixed conversion is running", async ({
    page,
  }) => {
    await gotoSettings(page, "/?databaseConversion=converting");

    await expect(page.getByText(/Converting…/)).toBeVisible({
      timeout: BOOTSTRAP_TIMEOUT,
    });
    const cancelButton = page.getByRole("button", { name: "Cancel" });
    await expect(cancelButton).toBeVisible();
    await saveCapture(page, "database-conversion-converting");

    await page.setViewportSize(NARROW_VIEWPORT);
    await expect(cancelButton).toBeVisible();
    await saveCapture(page, "database-conversion-converting-narrow");

    await cancelButton.click();
    await expect
      .poll(() =>
        page.evaluate(
          () =>
            window.__E2E__?.getInvokeCount("cancel_database_conversion") ?? 0,
        ),
      )
      .toBe(1);
  });

  test("shows an actionable message and technical details on failure", async ({
    page,
  }) => {
    await gotoSettings(page, "/?databaseConversion=actionRequired", {
      answerReminder: true,
    });

    await expect(
      page.getByText(
        "The conversion failed. Your existing data is unaffected and you can try again.",
      ),
    ).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });

    const details = page.getByText("Technical details");
    await expect(details).toBeVisible();
    // Collapsed by default - the diagnostic is reachable, not shown by
    // default in the normal flow.
    await expect(
      page.getByText("ConversionFailed { step: Reconciling", { exact: false }),
    ).not.toBeVisible();
    await saveCapture(page, "database-conversion-action-required-collapsed");

    await details.click();
    await expect(
      page.getByText("ConversionFailed { step: Reconciling", { exact: false }),
    ).toBeVisible();
    await saveCapture(page, "database-conversion-action-required-expanded");

    await page.setViewportSize(NARROW_VIEWPORT);
    await expect(details).toBeVisible();
    await saveCapture(page, "database-conversion-action-required-narrow");
  });

  test("shows the one-time completion notice after a successful conversion", async ({
    page,
  }) => {
    await gotoSettings(page, "/?databaseConversion=converting");

    await expect(page.getByText(/Converting…/)).toBeVisible({
      timeout: BOOTSTRAP_TIMEOUT,
    });

    // The hook's own converting -> nativeAuthoritative transition (not a
    // fixed initial state) is what triggers the notice - driven explicitly
    // here rather than by a timer, see `completeDatabaseConversion`'s own
    // documentation for why.
    await page.evaluate(() => window.__E2E__?.completeDatabaseConversion());
    await expect(
      page.getByRole("heading", { name: "Conversion complete" }),
    ).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    // The offer copy and the plain "converted" line are gone: the notice
    // is a follow-up to the action, not a description of the setting.
    await expect(page.getByText(/^Switch the local database/)).toHaveCount(0);
    await expect(
      page.getByText("The database has been converted to the native format."),
    ).toHaveCount(0);

    const noticeTitle = page.getByText(
      "More history now fits in the same space",
    );
    await expect(noticeTitle).toBeVisible();
    await expect(page.getByText(/This notice appears only once/)).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Set to 1 Year" }),
    ).toBeVisible();
    const keepButton = page.getByRole("button", {
      name: "Keep Current Setting",
    });
    await expect(keepButton).toBeVisible();
    await saveCapture(page, "database-conversion-complete-notice");

    await page.setViewportSize(NARROW_VIEWPORT);
    await expect(noticeTitle).toBeVisible();
    await saveCapture(page, "database-conversion-complete-notice-narrow");

    await keepButton.click();
    await expect(noticeTitle).toHaveCount(0);
    // Nothing is left to configure, so the section leaves with the notice.
    await expect(
      page.getByRole("heading", { name: "Native Database" }),
    ).toHaveCount(0);
  });
});

test.describe("database conversion app-root prompt dialog", () => {
  test("appears on the default landing screen (no Insights visit needed), converts in place, and completes", async ({
    page,
  }) => {
    // Default landing screen for grouped navigation is Performance, not
    // Settings or Insights - the dialog must appear there too, since users
    // must see it right after updating without opening the Insights screen.
    await gotoApp(page, {
      path: "/?databaseConversion=sqliteAuthoritative",
    });

    const dialog = page.getByRole("alertdialog");
    await expect(dialog).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await expect(
      dialog.getByText("Your database will need an update soon"),
    ).toBeVisible();
    const convertButton = dialog.getByRole("button", { name: "Convert Now" });
    await expect(convertButton).toBeVisible();
    const laterButton = dialog.getByRole("button", { name: "Later" });
    await expect(laterButton).toBeVisible();
    await expect(
      dialog.getByText(
        "Free space needed to convert: 3 GB (available: 120 GB)",
      ),
    ).toBeVisible();
    // Keyboard focus starts inside and cannot tab out to the app behind.
    await expect(
      dialog.getByText("Your database will need an update soon"),
    ).toBeFocused();
    await page.keyboard.press("Tab");
    await expect(laterButton).toBeFocused();
    await page.keyboard.press("Tab");
    await expect(convertButton).toBeFocused();
    await page.keyboard.press("Tab");
    await expect(laterButton).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeVisible();
    await saveCapture(page, "database-conversion-prompt-dialog");

    await page.setViewportSize(NARROW_VIEWPORT);
    await expect(convertButton).toBeVisible();
    const overflow = await dialog.evaluate((el) => ({
      scrollWidth: el.scrollWidth,
      clientWidth: document.documentElement.clientWidth,
    }));
    expect(overflow.scrollWidth).toBeLessThanOrEqual(overflow.clientWidth);
    await saveCapture(page, "database-conversion-prompt-dialog-narrow");

    await page.setViewportSize({ width: 1280, height: 800 });
    await convertButton.click();

    await expect(page.getByText(/Converting…/)).toBeVisible({
      timeout: BOOTSTRAP_TIMEOUT,
    });
    await saveCapture(page, "database-conversion-prompt-dialog-converting");

    // Driven explicitly rather than by a timer - see
    // `completeDatabaseConversion`'s own documentation for why.
    await page.evaluate(() => window.__E2E__?.completeDatabaseConversion());
    await expect(
      dialog.getByRole("heading", { name: "Conversion complete" }),
    ).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await expect(dialog.getByText("Database updated")).toBeVisible();
    await expect(
      dialog.getByText("Your database will need an update soon"),
    ).toHaveCount(0);
    const noticeTitle = page.getByText(
      "More history now fits in the same space",
    );
    await expect(noticeTitle).toBeVisible();
    await saveCapture(page, "database-conversion-prompt-dialog-complete");

    await dialog.getByRole("button", { name: "Keep Current Setting" }).click();
    await expect(page.getByRole("alertdialog")).toHaveCount(0);
  });

  test("cancelling offers another attempt or Later", async ({ page }) => {
    await gotoApp(page, {
      path: "/?databaseConversion=sqliteAuthoritative",
    });

    const dialog = page.getByRole("alertdialog");
    await dialog
      .getByRole("button", { name: "Convert Now" })
      .click({ timeout: BOOTSTRAP_TIMEOUT });
    await dialog.getByRole("button", { name: "Cancel" }).click();

    await expect(
      dialog.getByRole("button", { name: "Try Again" }),
    ).toBeVisible();
    await dialog.getByRole("button", { name: "Later" }).click();
    await expect(page.getByRole("alertdialog")).toHaveCount(0);
  });

  test("a failed conversion can be put off, and Settings still offers a retry", async ({
    page,
  }) => {
    await gotoApp(page, {
      path: "/?databaseConversion=sqliteAuthoritative",
    });

    const dialog = page.getByRole("alertdialog");
    await dialog
      .getByRole("button", { name: "Convert Now" })
      .click({ timeout: BOOTSTRAP_TIMEOUT });
    await page.evaluate(() => window.__E2E__?.failDatabaseConversion());

    const laterButton = dialog.getByRole("button", { name: "Later" });
    await expect(laterButton).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await expect(
      dialog.getByRole("button", { name: "Try Again" }),
    ).toBeVisible();
    await saveCapture(page, "database-conversion-prompt-dialog-failed");
    await page.setViewportSize(NARROW_VIEWPORT);
    await saveCapture(page, "database-conversion-prompt-dialog-failed-narrow");

    await laterButton.click();
    await expect(page.getByRole("alertdialog")).toHaveCount(0);

    await page.setViewportSize({ width: 1280, height: 800 });
    await navigateTo(page, "settings");
    await expect(page.getByRole("button", { name: "Try Again" })).toBeVisible();
  });

  test("a first window close is answered over the conversion reminder", async ({
    page,
  }) => {
    await gotoApp(page, {
      path: "/?databaseConversion=sqliteAuthoritative&firstClose=1",
    });
    const convertButton = page.getByRole("button", { name: "Convert Now" });
    await expect(convertButton).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });

    await page.evaluate(() => window.__E2E__?.requestFirstClose());

    const dialog = page.getByRole("alertdialog");
    await expect(dialog).toHaveCount(1);
    await expect(convertButton).toHaveCount(0);
    await saveCapture(page, "database-conversion-first-close");
    await dialog
      .getByRole("button", { name: "Continue in Background" })
      .click();

    await expect(convertButton).toBeVisible();
  });

  test("appears while Insights recording is disabled", async ({ page }) => {
    await gotoApp(page, {
      path: "/?databaseConversion=sqliteAuthoritative&insightsRecording=disabled",
    });

    await expect(
      page
        .getByRole("alertdialog")
        .getByRole("button", { name: "Convert Now" }),
    ).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
  });

  test("never appears while converting, nor once native is already authoritative", async ({
    page,
  }) => {
    await gotoApp(page, { path: "/?databaseConversion=converting" });

    await expect(page.getByTestId("performance-screen")).toBeVisible({
      timeout: BOOTSTRAP_TIMEOUT,
    });
    await expect(page.getByRole("alertdialog")).toHaveCount(0);

    await page.evaluate(() => window.__E2E__?.completeDatabaseConversion());
    // A negative assertion: give the hook's active poll (armed while
    // converting) a full cycle to pick up the explicit transition before
    // confirming the dialog still never appeared.
    await page.waitForTimeout(1_000);
    await expect(page.getByRole("alertdialog")).toHaveCount(0);
  });
});
