// Short names for disks, for which there is little room: `C:`, `/` and `/home` as they are, and `/mnt/data` as `data`.
// Disks that would get the same one keep as many more folders as tell them apart: `/mnt/a/data` is then `a/data`.
export function diskLabels(names) {
  const label = (name, folders) => {
    const parts = name.split("/");
    return parts.length > folders + 1 ? parts.slice(-folders).join("/") : name;
  };
  const labels = names.map((name) => label(name, 1));
  for (let folders = 2; new Set(labels).size < new Set(names).size; folders++) {
    const twice = labels.map((own) => labels.filter((other) => other === own).length > 1);
    names.forEach((name, i) => { if (twice[i]) labels[i] = label(name, folders); });
  }
  return labels;
}
