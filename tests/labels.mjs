// Run with `node tests/labels.mjs`. Any JavaScript engine with modules will do.
import { diskLabels } from "../mods/koostik-stats/labels.js";

const cases = [
  [["C:", "D:"], ["C:", "D:"]],
  [["/", "/home", "/mnt/data"], ["/", "/home", "data"]],
  [["/mnt/a/data", "/srv/data", "/mnt/other"], ["a/data", "/srv/data", "other"]],
  [["/mnt/x/data", "/srv/x/data"], ["/mnt/x/data", "/srv/x/data"]],
  [["/x/data", "/mnt/x/data"], ["/x/data", "x/data"]],
  [["/data", "/mnt/data"], ["/data", "data"]],
  [[], []],
];
for (const [names, wanted] of cases) {
  const got = diskLabels(names);
  if (JSON.stringify(got) !== JSON.stringify(wanted)) throw new Error(`${names} became ${got}, not ${wanted}`);
}
console.log(`${cases.length} label tests passed`);
