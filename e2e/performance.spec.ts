import { expect, test } from "@playwright/test";
import {
  capturePath,
  gotoApp,
  navigateTo,
  saveCapture,
  seedHardwareHistory,
} from "./helpers";

test.describe("Grouped navigation destinations", () => {
  test("moves between the Performance and System Specifications destinations without keeping the other mounted", async ({
    page,
  }) => {
    await gotoApp(page);

    // Both screens are side-menu destinations now, so selection is reported as
    // the current page on the menu entries rather than as a selected tab.
    const performanceEntry = page.getByRole("button", {
      name: "Open Performance",
    });
    const specificationsEntry = page.getByRole("button", {
      name: "Open System Specifications",
    });
    await expect(performanceEntry).toHaveAttribute("aria-current", "page");
    await expect(specificationsEntry).not.toHaveAttribute(
      "aria-current",
      "page",
    );
    await expect(page.getByTestId("performance-screen")).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Copy hardware report" }),
    ).toHaveCount(0);

    await navigateTo(page, "systemSpecifications");
    await expect(specificationsEntry).toHaveAttribute("aria-current", "page");
    await expect(performanceEntry).not.toHaveAttribute("aria-current", "page");
    await expect(page.getByTestId("performance-screen")).toHaveCount(0);
    await expect(page.getByTestId("system-specifications-sheet")).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Copy specs" }),
    ).toBeVisible();
    await expect(page.getByTestId("live-process-table")).toHaveCount(0);
    await expect(page.getByText("Thread Count")).toHaveCount(0);
    await expect(page.getByText("Operating system")).toBeVisible();
    await expect(page.getByText("x86_64")).toBeVisible();
    await expect(
      page.getByText("Network information is unavailable on this system."),
    ).toBeVisible();

    await navigateTo(page, "settings");
    await navigateTo(page, "systemSpecifications");
    await expect(page.getByTestId("system-specifications-sheet")).toBeVisible();
    await saveCapture(page, "system-specifications-desktop");

    await page.setViewportSize({ width: 520, height: 800 });
    await saveCapture(page, "system-specifications-compact-window");

    await navigateTo(page, "performance");
    await expect(page.getByTestId("performance-screen")).toBeVisible();
  });

  test("lands upgrading users on a destination that still exists", async ({
    page,
  }) => {
    // A stored selection from the retired Grouped Dashboard destination.
    await gotoApp(page, { path: "/?storedDisplay=groupedDashboard" });
    await expect(page.getByTestId("performance-screen")).toBeVisible();

    // Classic-only screens are not destinations in grouped navigation either.
    await gotoApp(page, { path: "/?storedDisplay=usage" });
    await expect(page.getByTestId("performance-screen")).toBeVisible();

    // A destination both layouts share survives untouched.
    await page.goto("/?storedDisplay=insights");
    await expect(
      page.getByRole("button", { name: "Open Insights" }),
    ).toHaveAttribute("aria-current", "page");
    await expect(page.getByTestId("performance-screen")).toHaveCount(0);
  });

  test("switches views and unmounts content outside the active view", async ({
    page,
  }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    await expect(page.getByRole("tab", { name: "Panels" })).toHaveAttribute(
      "data-state",
      "active",
    );
    await expect(page.getByTestId("performance-current-values")).toBeVisible();
    await expect(page.getByTestId("performance-usage-graphs")).toBeVisible();
    await expect(page.getByTestId("live-process-table")).toBeVisible();

    await page.getByRole("tab", { name: "Compact" }).click();
    await expect(page.getByTestId("performance-compact-strip")).toBeVisible();
    await expect(page.getByTestId("performance-current-values")).toHaveCount(0);
    await expect(page.getByTestId("performance-usage-graphs")).toHaveCount(0);
    await expect(page.getByTestId("live-process-table")).toHaveCount(0);

    await navigateTo(page, "settings");
    await navigateTo(page, "performance");
    await expect(page.getByRole("tab", { name: "Compact" })).toHaveAttribute(
      "data-state",
      "active",
    );

    await page.getByRole("tab", { name: "Monitor" }).click();
    await expect(page.getByTestId("performance-usage-graphs")).toBeVisible();
    await expect(page.getByTestId("performance-current-values")).toHaveCount(0);
    await expect(page.getByTestId("live-process-table")).toHaveCount(0);
    await saveCapture(page, "performance-monitor-desktop");
  });

  test("shares Power Draw modes between the Panels power panel and Monitor", async ({
    page,
  }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    const powerPanel = page.getByTestId("performance-panel-power");
    await expect(powerPanel).toBeVisible();
    await expect(
      powerPanel.getByTestId("performance-power-mode-switcher"),
    ).toBeVisible();
    await expect(
      powerPanel.getByRole("tab", { name: "Current" }),
    ).toHaveAttribute("data-state", "active");
    await powerPanel.getByRole("tab", { name: "Graph" }).click();
    await expect(
      powerPanel.getByTestId("performance-power-graph"),
    ).toBeVisible();
    await saveCapture(page, "performance-panels-power-graph");

    await page.getByRole("tab", { name: "Monitor" }).click();
    await expect(page.getByRole("tab", { name: "Graph" })).toHaveAttribute(
      "data-state",
      "active",
    );
    await expect(page.getByTestId("performance-power-graph")).toBeVisible();
    await page.getByRole("tab", { name: "Current" }).click();

    await expect(
      page.getByTestId("performance-power-mode-switcher"),
    ).toBeVisible();
    await expect(page.getByRole("tab", { name: "Current" })).toHaveAttribute(
      "data-state",
      "active",
    );
    await expect(
      page.getByTestId("performance-monitor-power-rail"),
    ).toContainText("Package");
    await saveCapture(page, "performance-monitor-power-current");

    await page.getByRole("tab", { name: "Graph" }).click();
    await expect(page.getByTestId("performance-power-graph")).toBeVisible();
    await expect(
      page.getByTestId("performance-monitor-power-rail"),
    ).toHaveCount(0);
    await saveCapture(page, "performance-monitor-power-graph");

    await page.setViewportSize({ width: 520, height: 800 });
    await expect(
      page.getByTestId("performance-power-mode-switcher"),
    ).toBeVisible();
    await expect(page.getByTestId("performance-power-graph")).toBeVisible();
    // Measured through `expect.poll`: right after a viewport change the
    // Recharts ResponsiveContainer still has its previous width for a frame,
    // so a single read can see the chart overflowing a layout that settles a
    // moment later. Each entry is the overflow in px, so a failure names the
    // axis.
    const assertNoMonitorOverflow = async () => {
      await expect
        .poll(
          () =>
            page.evaluate(() => {
              const screen = document.querySelector<HTMLElement>(
                '[data-testid="performance-screen"]',
              );
              const root = document.documentElement;
              const overflowPx = (scroll: number, client: number) =>
                Math.max(0, scroll - client);
              return {
                documentWidth: overflowPx(root.scrollWidth, root.clientWidth),
                documentHeight: overflowPx(
                  root.scrollHeight,
                  root.clientHeight,
                ),
                screenWidth: overflowPx(
                  screen?.scrollWidth ?? 0,
                  screen?.clientWidth ?? 0,
                ),
                screenHeight: overflowPx(
                  screen?.scrollHeight ?? 0,
                  screen?.clientHeight ?? 0,
                ),
              };
            }),
          { message: "Monitor view overflows its container (px per axis)" },
        )
        .toEqual({
          documentWidth: 0,
          documentHeight: 0,
          screenWidth: 0,
          screenHeight: 0,
        });
    };

    await assertNoMonitorOverflow();
    await saveCapture(page, "performance-monitor-power-graph-compact-window");

    await page.getByRole("tab", { name: "Current" }).click();
    await expect(
      page.getByTestId("performance-monitor-power-rail"),
    ).toBeVisible();
    await expect(page.getByTestId("performance-power-graph")).toHaveCount(0);
    await assertNoMonitorOverflow();
    await saveCapture(page, "performance-monitor-power-current-compact-window");

    await page.getByRole("tab", { name: "Graph" }).click();

    await navigateTo(page, "settings");
    await navigateTo(page, "performance");
    await expect(page.getByRole("tab", { name: "Monitor" })).toHaveAttribute(
      "data-state",
      "active",
    );
    await expect(page.getByRole("tab", { name: "Graph" })).toHaveAttribute(
      "data-state",
      "active",
    );
    await expect(page.getByTestId("performance-power-graph")).toBeVisible();
  });

  test("labels Usage Graph and Power Draw targets separately in Settings", async ({
    page,
  }) => {
    await gotoApp(page);
    await navigateTo(page, "settings");

    await expect(
      page.getByRole("heading", { name: "Display Targets" }),
    ).toBeVisible();
    await expect(
      page.getByRole("heading", { name: "Usage Graph", exact: true }),
    ).toBeVisible();
    await expect(
      page.getByRole("heading", { name: "Power Draw", exact: true }),
    ).toBeVisible();
    await saveCapture(page, "settings-display-targets");
  });

  test("attributes the GPU readings to a named adapter the user can change", async ({
    page,
  }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    const gpuInstrument = page.getByTestId("performance-metric-gpu");
    const primary = page.getByRole("button", { name: "HV Fixture GPU 8GB" });
    const secondary = page.getByRole("button", { name: "HV Fixture iGPU" });

    // Exactly one control per physical adapter. The fixture's inventory ids
    // and live ids differ on purpose, so a join across the two namespaces
    // would show four controls here, two of them permanently silent.
    await expect(
      page.getByTestId("performance-gpu-selector").getByRole("button"),
    ).toHaveCount(2);

    // Both adapters are reachable and the readings say which one they are.
    await expect(primary).toHaveAttribute("aria-pressed", "true");
    await expect(secondary).toHaveAttribute("aria-pressed", "false");
    await expect(gpuInstrument).toContainText("VRAM 4.0/8 GB");
    await expect(gpuInstrument).toContainText(/core \d+ MHz/);
    await expect(gpuInstrument).toContainText("memory 1188 MHz");
    await expect(gpuInstrument).toContainText("clock limit: power limit");

    await secondary.click();
    await expect(secondary).toHaveAttribute("aria-pressed", "true");
    await expect(gpuInstrument).toContainText("VRAM 1.0/2 GB");
    await expect(gpuInstrument).not.toContainText("VRAM 4.0/8 GB");
    // A GPU whose clocks cannot be read says so instead of showing 0 MHz.
    await expect(gpuInstrument).toContainText("clocks not supported");
    await expect(gpuInstrument).not.toContainText("clock limit");
    await expect(gpuInstrument).not.toContainText("MHz");

    await saveCapture(page, "performance-gpu-selector-desktop");

    // The choice is explicit user intent, so it outlives leaving the screen.
    await navigateTo(page, "systemSpecifications");
    await navigateTo(page, "performance");
    await expect(
      page.getByRole("button", { name: "HV Fixture iGPU" }),
    ).toHaveAttribute("aria-pressed", "true");

    // Monitor mounts only the graph, so the selector is its sole attribution.
    await page.getByRole("tab", { name: "Monitor" }).click();
    await expect(page.getByTestId("performance-usage-graphs")).toBeVisible();
    await expect(
      page.getByRole("button", { name: "HV Fixture iGPU" }),
    ).toHaveAttribute("aria-pressed", "true");
    await saveCapture(page, "performance-gpu-selector-monitor");

    await page.getByRole("tab", { name: "Panels" }).click();

    // ...and the Compact strip reports the same adapter rather than its own.
    await page.getByRole("tab", { name: "Compact" }).click();
    // The label drops the words both fixture adapters share, so a narrow strip
    // keeps the part that tells them apart.
    const strip = page.getByTestId("performance-compact-strip");
    await expect(strip).toContainText("GPU: iGPU");
    await expect(strip).not.toContainText("GPU 8GB");
    await saveCapture(page, "performance-gpu-selector-compact");
  });

  test("charts the clocks of the selected GPU", async ({ page }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    const panel = page.getByTestId("performance-panel-gpuClocks");
    await panel.scrollIntoViewIfNeeded();
    await expect(
      panel.getByRole("heading", { name: "GPU clocks" }),
    ).toBeVisible();
    for (const metric of ["core", "memory"]) {
      const chart = panel.getByTestId(`performance-gpu-clock-${metric}`);
      await expect(chart).toContainText(/\d+ MHz/);
      // A steady clock is a flat line, which has no height to be "visible".
      await expect(chart.locator(".recharts-area-curve")).toHaveAttribute(
        "d",
        /^M[\d.,]+C/,
      );
    }
    await saveCapture(page, "performance-gpu-clocks-desktop");

    await page.setViewportSize({ width: 520, height: 800 });
    await panel.scrollIntoViewIfNeeded();
    await saveCapture(page, "performance-gpu-clocks-compact");
    await page.setViewportSize({ width: 1280, height: 800 });

    // The iGPU fixture reports no clocks: the panel must say so, not keep
    // showing the other adapter's charts.
    await page
      .getByTestId("performance-gpu-selector")
      .getByRole("button", { name: "HV Fixture iGPU" })
      .click();
    await expect(panel).toContainText(
      "This GPU does not support clock readings.",
    );
    await expect(panel.getByTestId("performance-gpu-clock-core")).toHaveCount(
      0,
    );
    await panel.scrollIntoViewIfNeeded();
    await saveCapture(page, "performance-gpu-clocks-unsupported");
  });

  test("persists panel visibility edited in the panels view", async ({
    page,
  }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    await page.getByTestId("performance-edit-toggle").click();
    // A fresh layout shows every panel, so the strip offers none yet.
    const hiddenStrip = page.getByTestId("performance-hidden-panels");
    await expect(hiddenStrip.getByRole("button")).toHaveCount(0);

    await page.getByRole("button", { name: "Hide Usage graphs" }).click();
    await expect(
      hiddenStrip.getByRole("button", { name: "Show Usage graphs" }),
    ).toBeVisible();
    await expect(page.getByTestId("performance-usage-graphs")).toHaveCount(0);

    await saveCapture(page, "performance-panels-editing-desktop");

    await page.getByTestId("performance-edit-toggle").click();
    await expect(page.getByTestId("performance-hidden-panels")).toHaveCount(0);

    await navigateTo(page, "settings");
    await navigateTo(page, "performance");
    await expect(page.getByTestId("performance-usage-graphs")).toHaveCount(0);
    await expect(page.getByTestId("live-process-table")).toBeVisible();

    await page.getByTestId("performance-edit-toggle").click();
    await page.getByRole("button", { name: "Show Usage graphs" }).click();
    await expect(page.getByTestId("performance-usage-graphs")).toBeVisible();
  });

  test("shows every panel in a fresh layout without a discovery badge", async ({
    page,
  }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    for (const panel of [
      "usageGraphs",
      "processTable",
      "perCore",
      "motherboardSensors",
      "power",
    ]) {
      await expect(
        page.getByTestId(`performance-panel-${panel}`),
      ).toBeVisible();
    }
    await expect(
      page.getByTestId("performance-panel-motherboardSensors"),
    ).toContainText("SYSTIN");
    await expect(page.getByTestId("performance-edit-badge")).toHaveCount(0);
  });

  test("badges Edit panels once for hidden panels in an upgraded layout", async ({
    page,
  }) => {
    await gotoApp(page, { path: "/?legacyPerformanceLayout=1" });
    await seedHardwareHistory(page);

    // The saved visibility is preserved exactly: nothing is shown or hidden.
    await expect(page.getByTestId("performance-panel-perCore")).toHaveCount(0);
    await expect(
      page.getByTestId("performance-panel-motherboardSensors"),
    ).toHaveCount(0);
    // Panels introduced after the layout was saved join it hidden.
    await expect(page.getByTestId("performance-panel-network")).toHaveCount(0);
    await expect(
      page.getByTestId("performance-panel-externalSensorDevices"),
    ).toHaveCount(0);
    await expect(page.getByTestId("performance-panel-gpuClocks")).toHaveCount(
      0,
    );

    const toggle = page.getByTestId("performance-edit-toggle");
    await expect(page.getByTestId("performance-edit-badge")).toHaveText("5");
    await expect(toggle).toHaveAccessibleName(
      "Edit panels (5 hidden panels not yet reviewed)",
    );
    await saveCapture(page, "performance-edit-badge-desktop");

    await page.setViewportSize({ width: 520, height: 800 });
    await expect(page.getByTestId("performance-edit-badge")).toBeVisible();
    await saveCapture(page, "performance-edit-badge-compact-window");
    await page.setViewportSize({ width: 1280, height: 800 });

    await toggle.click();
    await expect(page.getByTestId("performance-hidden-panels")).toBeVisible();
    await toggle.click();
    await expect(page.getByTestId("performance-edit-badge")).toHaveCount(0);
    await expect(toggle).toHaveAccessibleName("Edit panels");

    await navigateTo(page, "settings");
    await navigateTo(page, "performance");
    await expect(page.getByTestId("performance-edit-badge")).toHaveCount(0);
  });

  test("shows cooling and power devices in a fresh Linux layout", async ({
    page,
  }) => {
    await gotoApp(page, { path: "/?platform=linux" });
    await seedHardwareHistory(page);

    const panel = page.getByTestId("performance-panel-externalSensorDevices");
    await expect(
      panel.getByRole("heading", { name: "Cooling and power devices" }),
    ).toBeVisible();
    await expect(
      panel.getByRole("region", { name: "NZXT Kraken X42–X72" }),
    ).toContainText("1180 RPM (Active)");
    // Two identical PSUs are told apart by an ordinal in key order.
    await expect(
      panel.getByRole("region", { name: "Corsair HX750i #1" }),
    ).toContainText("0 RPM (Inactive)");
    await expect(
      panel.getByRole("region", { name: "Corsair HX750i #2" }),
    ).toContainText("N/A");
    await expect(page.getByTestId("performance-edit-badge")).toHaveCount(0);

    await panel.scrollIntoViewIfNeeded();
    await panel.screenshot({
      path: capturePath("performance-external-sensor-devices-desktop-dark"),
    });

    await page.setViewportSize({ width: 520, height: 800 });
    await panel.scrollIntoViewIfNeeded();
    await panel.screenshot({
      path: capturePath("performance-external-sensor-devices-compact-dark"),
    });

    // The light palette, applied the way the theme hook does.
    await page.evaluate(() => {
      document.documentElement.classList.remove("dark");
      document.documentElement.classList.add("light");
    });
    await panel.scrollIntoViewIfNeeded();
    await panel.screenshot({
      path: capturePath("performance-external-sensor-devices-compact-light"),
    });
    await page.setViewportSize({ width: 1280, height: 800 });
    await panel.scrollIntoViewIfNeeded();
    await panel.screenshot({
      path: capturePath("performance-external-sensor-devices-desktop-light"),
    });
  });

  test("shows cooling and power devices in a fresh Windows layout", async ({
    page,
  }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    const panel = page.getByTestId("performance-panel-externalSensorDevices");
    await expect(
      panel.getByRole("heading", { name: "Cooling and power devices" }),
    ).toBeVisible();
    await expect(page.getByTestId("performance-edit-badge")).toHaveCount(0);
  });

  test("does not badge a panel the user hid on purpose", async ({ page }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    const toggle = page.getByTestId("performance-edit-toggle");
    await toggle.click();
    await page.getByRole("button", { name: "Hide Per-core usage" }).click();
    await toggle.click();

    await expect(page.getByTestId("performance-panel-perCore")).toHaveCount(0);
    await expect(page.getByTestId("performance-edit-badge")).toHaveCount(0);
  });

  test("offers two columns only while the window can hold them", async ({
    page,
  }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    const grid = page.locator("[data-panel-columns]");
    await expect(grid).toHaveAttribute("data-panel-columns", "1");

    await page.setViewportSize({ width: 1600, height: 900 });
    await page.getByRole("tab", { name: "Two columns" }).click();
    await expect(grid).toHaveAttribute("data-panel-columns", "2");

    const wideColumns = await grid.evaluate(
      (element) => window.getComputedStyle(element).gridTemplateColumns,
    );
    expect(wideColumns.split(" ")).toHaveLength(2);

    await saveCapture(page, "performance-panels-two-column-desktop");

    // The request is an upper bound: a narrow window still renders one column.
    await page.setViewportSize({ width: 900, height: 900 });
    const narrowColumns = await grid.evaluate(
      (element) => window.getComputedStyle(element).gridTemplateColumns,
    );
    expect(narrowColumns.split(" ")).toHaveLength(1);
    await expect(grid).toHaveAttribute("data-panel-columns", "2");
  });

  test("expands Compact to a chrome-free mini monitor", async ({ page }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    await page.getByRole("tab", { name: "Compact" }).click();
    await page.getByTestId("performance-compact-expand").click();

    const fullScreen = page.getByTestId("performance-compact-fullscreen");
    await expect(fullScreen).toBeVisible();
    await expect(page.getByTestId("performance-compact-strip")).toBeVisible();
    // Nothing else is reachable: the rest of the app is inert behind the
    // layer, so no tabs, headings, or side-menu buttons remain exposed.
    await expect(page.getByRole("tab")).toHaveCount(0);
    await expect(
      page.getByRole("heading", { name: "Performance" }),
    ).toHaveCount(0);
    await expect(
      page.getByRole("button", { name: "Open Settings" }),
    ).toHaveCount(0);
    await expect(
      page.getByTestId("performance-compact-collapse"),
    ).toContainText("Exit full screen");

    // The strip actually fills the viewport rather than sitting in a card.
    const viewport = page.viewportSize();
    const box = await fullScreen.boundingBox();
    expect(box?.width).toBe(viewport?.width);
    expect(box?.height).toBe(viewport?.height);

    await saveCapture(page, "performance-compact-fullscreen");

    await page.keyboard.press("Escape");
    await expect(fullScreen).toHaveCount(0);
    await expect(page.getByRole("tab", { name: "Compact" })).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Open Settings" }),
    ).toBeVisible();

    // The labelled control exits as well as Escape.
    await page.getByTestId("performance-compact-expand").click();
    await expect(fullScreen).toBeVisible();
    await page.getByTestId("performance-compact-collapse").click();
    await expect(fullScreen).toHaveCount(0);
  });

  test("keeps the expanded strip inside a small corner window", async ({
    page,
  }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    // The mini monitor's own use case: a small window kept in a screen corner.
    await page.setViewportSize({ width: 520, height: 420 });
    await page.getByRole("tab", { name: "Compact" }).click();
    await page.getByTestId("performance-compact-expand").click();
    await expect(
      page.getByTestId("performance-compact-fullscreen"),
    ).toBeVisible();

    // burnin-root hides overflow, so a row wider than the window would clip
    // the sparkline instead of shrinking.
    const overflow = await page
      .getByTestId("performance-compact-row-cpu")
      .evaluate((row) => ({
        scrollWidth: row.scrollWidth,
        clientWidth: row.clientWidth,
      }));
    expect(overflow.scrollWidth).toBeLessThanOrEqual(overflow.clientWidth);

    await saveCapture(page, "performance-compact-fullscreen-small-window");
  });

  test("renders at desktop and compact viewports", async ({ page }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);
    await saveCapture(page, "performance-panels-desktop");

    await page.setViewportSize({ width: 520, height: 800 });
    await page.getByRole("tab", { name: "Compact" }).click();
    await expect(page.getByTestId("performance-compact-strip")).toBeVisible();
    await saveCapture(page, "performance-compact-window");
  });
});
