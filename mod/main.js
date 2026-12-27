// View only: every number comes from herdr-stats.exe, installed beside this file.
// The installer changes that name to suit the system.
// The panel's look follows claude-usage by Víctor Falcón (MIT, see THIRD-PARTY.txt in the repo).
import { View, div, svg } from "gpui-kit";
import { h_flex, v_flex, HoverCard } from "gpui-base";
import { appHome, checking, exec, layout, run, setShared, shared, theme, window } from "herdr";
import { HISTORY, RECENT, bandsOf, card, meter, nextPeaks, section, strip } from "./card.js";

const MOD = "koostik-stats";
const FOLDED_KEY = `${MOD}.folded`;
const SAMPLE_MS = 1000; // how long the sampler measures CPU and GPU for
const PAUSE_MS = 1000; // rest between samples
const RETRY_MS = 10000; // rest after a failure
const WARN = 75, HOT = 90; // percent
const NARROW = 160; // the app's own threshold for a folded sidebar
// Fixed sizes, so the block can be made exactly as tall as the panel.
const HEADER = 26, GROUP = 22, ROW = 20, PAD_TOP = 6, PAD_BOTTOM = 4, GAP = 6;
const CARD_DELAY = 250; // ms the pointer rests on CPU or GPU before its card shows

const GIB = 1024 ** 3;
const size = (bytes) => {
  const g = bytes / GIB;
  return g >= 1000 ? `${(g / 1024).toFixed(1)} TB` : `${g.toFixed(g < 100 ? 1 : 0)} GB`;
};
const percent = (used, total) => (total > 0 ? (used / total) * 100 : 0);

const clamp = (pct) => Math.round(Math.max(0, Math.min(100, pct)));

// `C:`, `/` or `/home` as they are, and `/mnt/data` as `data`, for which there is room.
const diskLabel = (name) => (name.lastIndexOf("/") > 0 ? name.slice(name.lastIndexOf("/") + 1) : name);

// A row with `card` shows one on hover, so it has no tip.
function toGroups({ cpu, cores, mem, gpus, disks }) {
  const gpu = gpus.length ? clamp(Math.max(...gpus.map((g) => g.pct))) : null;
  const space = (label, name, v) => ({
    label, pct: clamp(percent(v.used, v.total)), note: size(v.used),
    tip: `${name}: ${size(v.used)} of ${size(v.total)} used, ${size(v.total - v.used)} free`,
  });
  return [
    { name: "System", badge: size(mem.total), tip: "Processor, memory and graphics", rows: [
      { label: "CPU", pct: clamp(cpu), note: "", card: cores.length > 0, tip: "Processor use" },
      space("Memory", "Memory", mem),
      { label: "GPU", pct: gpu, note: "", card: gpus.length > 0, tip: "No GPU reading on this computer" },
    ] },
    { name: "Disks", badge: size(disks.reduce((sum, d) => sum + d.total, 0)), tip: "Space used on each drive",
      rows: disks.map((d) => space(diskLabel(d.name), `Disk ${d.name.replace(":", "")}`, d)) },
  ].filter((g) => g.rows.length);
}

const folded = () => shared(FOLDED_KEY) === true;
const rowsOf = (groups) => groups.flatMap((g) => g.rows);
const near = (groups) => rowsOf(groups).some((r) => r.pct >= WARN);
const color = (t, pct) => (pct === null ? t.dim : pct >= HOT ? t.ansi1 : pct >= WARN ? t.ansi3 : t.ansi2);

function ownNode(node) {
  if (node?.content?.mod === MOD) return node;
  for (const child of node?.children ?? []) {
    const found = ownNode(child);
    if (found) return found;
  }
  return null;
}

export default class Stats extends View {
  init(_props, cx) {
    this.groups = [{ name: "System", badge: null, tip: "Measuring…", rows: [] }];
    this.error = null;
    this.width = 268;
    this.open = null; // the row whose card is showing
    this.cpu = { name: "CPU", cores: [], history: [], peaks: [] };
    this.gpus = []; // { name, history, peaks }
    this.times = []; // when each of the last RECENT readings came
    if (!checking()) this.poll(cx);
  }

  poll(cx) {
    cx.spawn(async (cx) => {
      let next = PAUSE_MS;
      if (window()?.visible !== false) {
        try {
          const r = await exec(`${appHome()}/mods/${MOD}/herdr-stats.exe`, ["sample", String(SAMPLE_MS)], { timeout: 15000 });
          if (r.code !== 0) throw new Error(r.stderr.trim() || `herdr-stats exited with ${r.code}`);
          const reading = JSON.parse(r.stdout);
          this.record(reading);
          this.show(toGroups(reading), null, cx);
        } catch (e) {
          next = RETRY_MS;
          // The last reading stays, dimmed.
          this.show(this.groups, `Stats unavailable: ${e?.message ?? e}`, cx);
        }
      }
      cx.timer.after(next, (cx) => this.poll(cx));
    });
  }

  // What the cards draw. Kept up while they are closed, so they open with a past.
  record({ cpu_name, cpu, cores, gpus }) {
    const add = (list, value, max) => [...list, value].slice(-max);
    this.times = add(this.times, Date.now(), RECENT);
    this.cpu = { name: cpu_name || "CPU", cores, history: add(this.cpu.history, clamp(cpu), HISTORY), peaks: nextPeaks(this.cpu.peaks, bandsOf(cores)) };
    this.gpus = gpus.map((g, i) => {
      const before = this.gpus[i]?.name === g.name ? this.gpus[i].history : [];
      return { name: g.name, history: add(before, clamp(g.pct), RECENT) };
    });
  }

  // A redraw repaints the whole window, so skip it when nothing on screen changes.
  show(groups, error, cx) {
    const seen = () => JSON.stringify(folded() ? near(this.groups) : [this.groups, this.error]);
    const before = seen();
    this.groups = groups;
    this.error = error;
    if (this.open || seen() !== before) cx.notify();
  }

  narrow() {
    return this.width < NARROW;
  }

  height() {
    if (folded()) return PAD_TOP + HEADER;
    const rows = rowsOf(this.groups).length * (ROW + 1);
    const groups = this.narrow() ? 0 : this.groups.length * GROUP + (this.groups.length - 1) * GAP;
    return PAD_TOP + HEADER + 1 + groups + rows + PAD_BOTTOM;
  }

  // Keeps the block as tall as the panel. Only when it differs, so no loop.
  fit() {
    const node = ownNode(layout());
    const px = this.height();
    if (node?.id && node.size?.px !== px) run("layout.resize", { id: node.id, px });
  }

  bar(t, pct, height) {
    return div().w_full().h(height).rounded(height / 2).bg(t.border).relative()
      .child(div().absolute().left(0).top(0).h(height).rounded(height / 2).w(`${pct ?? 0}%`).bg(color(t, pct)));
  }

  row(t, r) {
    return this.withCard(t, r, h_flex().id(`stat-${r.label}`).h(ROW).px(10).gap(8).items_center().text_size(11)
      .when(Boolean(r.card), (el) => el.rounded(6).hover((s) => s.bg(t.hover)))
      .when(!r.card, (el) => el.tooltip(r.tip))
      .child(div().w(44).flex_none().truncate().text_color(t.dim).child(r.label))
      .child(div().flex_1().min_w(0).child(this.bar(t, r.pct, 4)))
      .child(h_flex().w(30).flex_none().justify_end().text_color(color(t, r.pct)).child(r.pct === null ? "—" : `${r.pct}%`))
      .child(h_flex().w(46).flex_none().justify_end().text_size(10.5).text_color(t.dim).child(r.note)));
  }

  // Opens the row's card to the right of the sidebar while the pointer rests on it.
  withCard(t, r, row) {
    if (!r.card) return row;
    return HoverCard.new(`card-${r.label}`).anchor("left_center").open_delay(CARD_DELAY).close_delay(100)
      .trigger(row)
      .content(this.open === r.label ? this.card(t, r.label) : div())
      .on_open_change((open, cx) => {
        if (open) this.open = r.label;
        else if (this.open === r.label) this.open = null;
        cx.notify();
      });
  }

  card(t, label) {
    if (label === "CPU") {
      const { name, cores, history, peaks } = this.cpu, bands = bandsOf(cores);
      return card(t, [
        section(t, color, { title: `${name} · ${cores.length} cores`, bands, count: bands.length, peaks,
          pct: history.at(-1), note: `top core ${clamp(Math.max(...cores))}%` }),
        strip(t, color, history),
      ]);
    }
    // A GPU's cores aren't reported, so its bands are its last readings.
    if (this.gpus.length > 2) return card(t, this.gpus.map((g) => meter(t, color, g.name, g.history.at(-1))));
    const seconds = Math.round((this.times.at(-1) - this.times[0]) / 1000);
    return card(t, this.gpus.map((g) => section(t, color, { title: seconds > 0 ? `${g.name} · last ${seconds} seconds` : g.name,
      bands: g.history, count: RECENT, peaks: [], pct: g.history.at(-1), note: "" })));
  }

  group(t, g) {
    return v_flex().gap(1)
      .child(h_flex().id(`group-${g.name}`).h(GROUP).px(10).gap(6).items_center().tooltip(this.error ?? g.tip)
        .child(div().text_size(12).text_color(t.foreground).child(g.name))
        .when(g.badge !== null, (el) => el.child(div().px(5).rounded(4).bg(t.hover).text_size(10).text_color(t.dim).child(g.badge)))
        .child(div().flex_1())
        .when(this.error !== null, (el) => el.child(div().text_size(11).font_bold().text_color(t.dim).child("!")))
        .when(this.error === null && !g.rows.length, (el) => el.child(div().text_size(11).text_color(t.dim).child("…"))))
      .children(g.rows.map((r) => this.row(t, r)));
  }

  // On the rail there is only room for a label over a thin bar.
  railRow(t, r) {
    return this.withCard(t, r, v_flex().id(`stat-${r.label}`).h(ROW).px(6).gap(2).justify_center()
      .when(!r.card, (el) => el.tooltip(this.error ?? `${r.label} ${r.pct ?? "—"}% · ${r.tip}`))
      .child(div().text_size(9).line_height(10).truncate().text_color(t.dim).child(r.label === "Memory" ? "MEM" : r.label))
      .child(this.bar(t, r.pct, 3)));
  }

  header(t) {
    const shut = folded(), narrow = this.narrow();
    return h_flex().id("stats-toggle").h(HEADER).items_center().rounded(8).cursor_pointer().text_size(11.5).text_color(t.dim)
      .px(narrow ? 0 : 10).gap(narrow ? 2 : 8).when(narrow, (el) => el.justify_center())
      .hover((s) => s.bg(t.hover).text_color(t.foreground))
      .on_click(() => setShared(FOLDED_KEY, !shut))
      .when(!narrow, (el) => el.child(div().flex_1().min_w(0).truncate().child("Computer")))
      // The dot an agent list uses for an agent that needs you, in red.
      .when(shut && near(this.groups), (el) => el.child(div().size(7).mx(3).flex_none().rounded(4).bg(t.ansi1)))
      .child(svg(`mods/${MOD}/chevron-${shut ? "right" : "down"}.svg`).size(11).flex_none());
  }

  body(t) {
    const rows = this.narrow()
      ? v_flex().gap(1).children(rowsOf(this.groups).map((r) => this.railRow(t, r)))
      : v_flex().gap(GAP).children(this.groups.map((g) => this.group(t, g)));
    return rows.pb(PAD_BOTTOM).when(this.error !== null, (el) => el.opacity(0.55));
  }

  render() {
    const t = theme();
    this.fit();
    return div().id("koostik-stats").size_full().overflow_hidden()
      .on_size_change((s, cx) => {
        const was = this.narrow();
        this.width = s.width;
        if (this.narrow() !== was) cx.notify();
      })
      .child(v_flex().px(this.narrow() ? 0 : 8).pt(PAD_TOP).gap(1)
        .child(this.header(t))
        .when(!folded(), (el) => el.child(this.body(t))));
  }
}
