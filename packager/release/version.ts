// Prints the version that the packages of a tag have.
//
// usage: node --experimental-strip-types packager/release/version.ts <tag>
//
// The MSI has room for one number after the version, up to 65535, so a prerelease
// becomes a number that keeps their order: v2.0.0-beta.3 is 2.0.0-20003.

const STAGES: Record<string, number> = {
  alpha: 10_000,
  beta: 20_000,
  rc: 30_000,
};

const tag = process.argv[2] ?? "";
const [, version, stage, count] =
  /^v(\d+\.\d+\.\d+)(?:-(alpha|beta|rc)\.(\d{1,4}))?$/.exec(tag) ?? [];
if (!version) throw new Error(`Not a tag of a release: '${tag}'`);
// 1.x has another interface and is released from its own branch.
if (Number.parseInt(version, 10) < 2) throw new Error(`${tag} is not 2.x`);

console.log(stage ? `${version}-${STAGES[stage] + Number(count)}` : version);
