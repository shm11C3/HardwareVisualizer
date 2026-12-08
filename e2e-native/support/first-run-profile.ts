import { readFile, stat } from "node:fs/promises";
import path from "node:path";

// The App resolves every one of these beside each other in the app data
// directory (hardviz/app/src/infrastructure/database/native_paths.rs and
// AUTHORITY_MARKER_FILE_NAME in hardviz-persistence's native_database).
const SQLITE_DATABASE_FILE_NAME = "hv-database.db";
const NATIVE_DATABASE_FILE_NAME = "hv-database.duckdb";
const AUTHORITY_MARKER_FILE_NAME = "hv-database.authority.json";
const SETTINGS_FILE_NAME = "settings.json";

export const FIRST_RUN_PROFILE_PROBLEMS = {
  nativeDatabaseMissing: `the first run did not create the native database (${NATIVE_DATABASE_FILE_NAME})`,
  selectionMarkerMissing: `the first run did not select the native database (${AUTHORITY_MARKER_FILE_NAME})`,
  sqliteDatabaseCreated: `a fresh install created the SQLite database (${SQLITE_DATABASE_FILE_NAME})`,
  retentionPeriodPersisted: `the first run saved a Hardware Archive Retention Period nobody chose (${SETTINGS_FILE_NAME})`,
} as const;

export type FirstRunProfileProblem = keyof typeof FIRST_RUN_PROFILE_PROBLEMS;

const statOrNull = async (filePath: string) => {
  try {
    return await stat(filePath);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw error;
  }
};

const isFile = async (filePath: string) =>
  (await statOrNull(filePath))?.isFile() ?? false;

// `retentionDays` and its legacy `refreshIntervalDays` alias are written only
// once the user saves a value; a default must stay unsaved so it can follow
// the database backend (#2136, #2246).
const hasSavedRetentionPeriod = async (settingsPath: string) => {
  if (!(await isFile(settingsPath))) return false;

  const settings: unknown = JSON.parse(await readFile(settingsPath, "utf8"));
  if (typeof settings !== "object" || settings === null) return false;

  const archive = (settings as Record<string, unknown>).hardwareArchive;
  if (typeof archive !== "object" || archive === null) return false;

  return "retentionDays" in archive || "refreshIntervalDays" in archive;
};

/**
 * What a first run must leave in an app data directory that was empty before
 * it started: a selected native database and no SQLite source (#2203), and
 * no Application Preference the user never chose. A developer profile always
 * holds earlier state, so these only show on a real fresh install.
 */
export const inspectFirstRunProfile = async (
  appDataDir: string,
): Promise<FirstRunProfileProblem[]> => {
  const at = (fileName: string) => path.join(appDataDir, fileName);
  const problems: FirstRunProfileProblem[] = [];

  if (!(await isFile(at(NATIVE_DATABASE_FILE_NAME)))) {
    problems.push("nativeDatabaseMissing");
  }
  if (!(await isFile(at(AUTHORITY_MARKER_FILE_NAME)))) {
    problems.push("selectionMarkerMissing");
  }
  if ((await statOrNull(at(SQLITE_DATABASE_FILE_NAME))) !== null) {
    problems.push("sqliteDatabaseCreated");
  }
  if (await hasSavedRetentionPeriod(at(SETTINGS_FILE_NAME))) {
    problems.push("retentionPeriodPersisted");
  }

  return problems;
};

export const assertFirstRunProfile = async (appDataDir: string) => {
  const problems = await inspectFirstRunProfile(appDataDir);

  if (problems.length > 0) {
    throw new Error(
      `Unexpected first-run profile in ${appDataDir}: ${problems
        .map((problem) => FIRST_RUN_PROFILE_PROBLEMS[problem])
        .join("; ")}`,
    );
  }
};
