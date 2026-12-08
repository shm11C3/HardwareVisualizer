import { mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
  assertFirstRunProfile,
  FIRST_RUN_PROFILE_PROBLEMS,
  inspectFirstRunProfile,
} from "./first-run-profile";

describe("first-run profile inspection", () => {
  let profile: string;

  const write = (fileName: string, contents = "") =>
    writeFile(path.join(profile, fileName), contents);

  const writeSelectedNativeDatabase = async () => {
    await write("hv-database.duckdb");
    await write("hv-database.authority.json", "{}");
  };

  beforeEach(async () => {
    profile = await mkdtemp(path.join(os.tmpdir(), "hardviz-first-run-"));
  });

  afterEach(async () => {
    await rm(profile, { force: true, recursive: true });
  });

  it("accepts a selected native database with only startup-owned settings", async () => {
    await writeSelectedNativeDatabase();
    await write(
      "settings.json",
      JSON.stringify({
        storageHealthIdentity: { hashKey: "0".repeat(64) },
        hardwareArchive: { enabled: true },
      }),
    );

    await expect(inspectFirstRunProfile(profile)).resolves.toEqual([]);
    await expect(assertFirstRunProfile(profile)).resolves.toBeUndefined();
  });

  it("accepts a profile without settings.json", async () => {
    await writeSelectedNativeDatabase();

    await expect(inspectFirstRunProfile(profile)).resolves.toEqual([]);
  });

  it("reports a missing native database and selection marker", async () => {
    await expect(inspectFirstRunProfile(profile)).resolves.toEqual([
      "nativeDatabaseMissing",
      "selectionMarkerMissing",
    ]);
  });

  it("reports a SQLite database created beside the native one", async () => {
    await writeSelectedNativeDatabase();
    await write("hv-database.db");

    await expect(inspectFirstRunProfile(profile)).resolves.toEqual([
      "sqliteDatabaseCreated",
    ]);
  });

  it.each(["retentionDays", "refreshIntervalDays"])(
    "reports a saved %s nobody chose",
    async (key) => {
      await writeSelectedNativeDatabase();
      await write(
        "settings.json",
        JSON.stringify({ hardwareArchive: { [key]: 30 } }),
      );

      await expect(inspectFirstRunProfile(profile)).resolves.toEqual([
        "retentionPeriodPersisted",
      ]);
    },
  );

  it("names every problem when the assertion fails", async () => {
    await write("hv-database.db");

    const error = await assertFirstRunProfile(profile).catch(
      (thrown: unknown) => thrown,
    );

    expect(error).toBeInstanceOf(Error);
    for (const problem of [
      "nativeDatabaseMissing",
      "selectionMarkerMissing",
      "sqliteDatabaseCreated",
    ] as const) {
      expect((error as Error).message).toContain(
        FIRST_RUN_PROFILE_PROBLEMS[problem],
      );
    }
  });
});
