// View only: every number comes from herdr-stats.exe, installed beside this file.
// The installer changes that name to suit the system.
// The panel's look follows claude-usage by Víctor Falcón (MIT, see THIRD-PARTY.txt in the repo).
import { View, div, svg } from "gpui-kit";
import { h_flex, v_flex, HoverCard } from "gpui-base";
import { appHome, checking, exec, layout, machines, run, setShared, shared, spaces, theme, window } from "herdr";
import { HISTORY, RECENT, bandsOf, card, meters, nextPeaks, section, strip, title } from "./card.js";

const MOD = "koostik-stats";
const FOLDED_KEY = `${MOD}.folded`;
const SAMPLE_MS = 1000; // how long the sampler measures CPU and GPU for
const PAUSE_MS = 1000; // rest between samples
const RETRY_MS = 10000; // rest after a failure
const WATCH_MS = 250; // how often to look whether another machine's space is shown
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

// Not every system says how warm its processor is.
const celsius = (temp) => (Number.isFinite(temp) ? `${Math.round(temp)} °C` : "");
const watts = (used) => (Number.isFinite(used) ? `${Math.round(used)} W` : "");
// `254 W · 75 °C`, or as much of it as is known.
const drawOf = (g) => [watts(g.watts), celsius(g.temp)].filter(Boolean).join(" · ");
const clamp = (pct) => Math.round(Math.max(0, Math.min(100, pct)));

// The machine the shown space is on; null is this computer.
const here = () => spaces().find((s) => s.active)?.machine ?? null;

// Another machine runs its own installed copy. Commands start in the home folder there. Its system isn't known,
// so the first of these that starts is kept: a shell for Linux and macOS, then the one Windows has.
// (No `.exe` here: the installer would change it to suit this computer.)
const REMOTE = [
  ["sh", ["-c", `x="\${HERDR_APP_HOME:-\${XDG_CONFIG_HOME:-$HOME/.config}/herdr-app}/mods/${MOD}/herdr-stats"; [ -x "$x" ] || exit 127; exec "$x" sample ${SAMPLE_MS}`]],
  ["cmd", ["/c", `if exist .config\\herdr-app\\mods\\${MOD}\\main.js (.config\\herdr-app\\mods\\${MOD}\\herdr-stats sample ${SAMPLE_MS}) else exit 127`]],
];

// What is known of one machine. Kept while another is shown, so its past is there on the way back.
const unread = (machine) => ({
  machine,
  host: machine, // its name; this computer's comes with a reading
  groups: [], // none until its first reading
  error: null,
  stale: true, // shown again, but not measured again yet
  remote: null, // which of REMOTE works there
  cpu: { name: "CPU", history: [], processors: [] }, // processors: { cores, pct, temp, peaks }
  gpus: [], // { name, watts, temp, history }
  busiest: [], // the busiest GPU's load, reading by reading
  times: [], // when each of the last RECENT readings came
});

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

function output(r) {
  if (r.code !== 0) throw new Error(r.stderr.trim() || `herdr-stats exited with ${r.code}`);
  return r.stdout;
}

const span = (ms) => {
  const seconds = Math.round(ms / 1000);
  return seconds < 120 ? `${seconds} seconds` : `${Math.round(seconds / 60)} minutes`;
};

export default class Stats extends View {
  init(_props, cx) {
    this.width = 268;
    this.open = null; // the row whose card is showing
    this.known = new Map(); // machine -> unread(machine), filled in
    this.polled = undefined; // the machine being measured
    this.turn = 0; // goes up when that changes, which ends the last one's polling
    if (checking()) return;
    this.follow(cx);
    cx.timer.every(WATCH_MS, (cx) => this.follow(cx));
  }

  // The shown machine's readings.
  get now() {
    const machine = here();
    if (!this.known.has(machine)) this.known.set(machine, unread(machine));
    return this.known.get(machine);
  }

  // Measures the shown machine, and only that one. Drawing can't start work, so a timer looks.
  follow(cx) {
    const now = this.now;
    if (now.machine === this.polled) return;
    this.polled = now.machine;
    now.stale = true;
    this.poll(now, ++this.turn, cx);
  }

  poll(of, turn, cx) {
    cx.spawn(async (cx) => {
      let next = PAUSE_MS;
      if (window()?.visible !== false) {
        try {
          const reading = JSON.parse(await this.sample(of));
          this.update(of, cx, () => {
            this.record(of, reading);
            of.host = of.machine ?? reading.host;
            of.groups = toGroups(reading);
            of.error = null;
            of.stale = false;
          });
        } catch (e) {
          next = RETRY_MS;
          // The last reading stays, dimmed.
          this.update(of, cx, () => { of.error = `${e?.message ?? e}`; });
        }
      }
      if (turn === this.turn) cx.timer.after(next, (cx) => { if (turn === this.turn) this.poll(of, turn, cx); });
    });
  }

  // One reading, as JSON.
  async sample(of) {
    const { machine } = of;
    if (machine === null) return output(await exec(`${appHome()}/mods/${MOD}/herdr-stats.exe`, ["sample", String(SAMPLE_MS)], { timeout: 15000 }));
    if (machines().find((m) => m.name === machine)?.layout === "unavailable") throw new Error(`Can't reach ${machine}`);
    for (const way of of.remote ? [of.remote] : REMOTE) {
      let r;
      try {
        r = await exec(...way, { on: machine, timeout: 15000 });
      } catch (e) {
        if (/cannot start/.test(e?.message ?? e)) continue; // not that kind of system
        throw e;
      }
      if (r.code === 127) throw new Error("Not installed on this machine");
      of.remote = way;
      return output(r);
    }
    throw new Error(`Can't run programs on ${machine}`);
  }

  // What the cards draw. Kept up while they are closed, so they open with a past.
  record(of, { cpu_name, cpu, cores, processors = [{ pct: cpu, cores: cores.length }], gpus }) {
    const add = (list, value, max) => [...list, value].slice(-max);
    of.times = add(of.times, Date.now(), RECENT);
    let at = 0;
    of.cpu = { name: cpu_name || "CPU", history: add(of.cpu.history, clamp(cpu), HISTORY), processors: processors.map((p, i) => {
      const own = cores.slice(at, at += p.cores);
      return { cores: own, pct: clamp(p.pct), temp: celsius(p.temp), peaks: nextPeaks(of.cpu.processors[i]?.peaks ?? [], bandsOf(own)) };
    }) };
    if (gpus.length) of.busiest = add(of.busiest, clamp(Math.max(...gpus.map((g) => g.pct))), HISTORY);
    of.gpus = gpus.map((g, i) => {
      const before = of.gpus[i]?.name === g.name ? of.gpus[i].history : [];
      return { name: g.name, watts: g.watts, temp: g.temp, history: add(before, clamp(g.pct), RECENT) };
    });
  }

  // A redraw repaints the whole window, so skip it when nothing on screen changes.
  update(of, cx, change) {
    const seen = () => JSON.stringify(folded() ? [near(of.groups), of.host] : [of.host, of.groups, of.error, of.stale]);
    const before = seen();
    change();
    if (of.machine === here() && (this.open || seen() !== before)) cx.notify();
  }

  narrow() {
    return this.width < NARROW;
  }

  height() {
    if (folded()) return PAD_TOP + HEADER;
    const { groups: list } = this.now;
    if (!list.length) return PAD_TOP + HEADER + 1 + GROUP + PAD_BOTTOM;
    const rows = rowsOf(list).length * (ROW + 1);
    const groups = this.narrow() ? 0 : list.length * GROUP + (list.length - 1) * GAP;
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
      const { name, history, processors } = this.now.cpu, many = processors.length > 1;
      return card(t, [
        ...(processors.length > 2 ? [title(t, `${name} · ${processors.length} CPUs`),
          ...meters(t, color, processors.map((p, i) => ({ name: `CPU ${i + 1} · ${p.cores.length} cores${p.temp && ` · ${p.temp}`}`, pct: p.pct })))]
          : processors.map((p, i) => {
            const bands = bandsOf(p.cores);
            // One processor's figure is the row's own.
            return section(t, color, { title: `${name}${many ? ` · CPU ${i + 1} of ${processors.length}` : ""} · ${p.cores.length} cores`, bands, count: bands.length, peaks: p.peaks,
              pct: many ? p.pct : history.at(-1), note: `top core ${clamp(Math.max(...p.cores))}%`, temp: p.temp });
          })),
        strip(t, color, history),
      ]);
    }
    // A GPU's cores aren't reported, so its bands are its last readings.
    const { gpus, busiest, times } = this.now;
    if (gpus.length > 2) {
      return card(t, [
        title(t, `${gpus.length} GPUs`),
        // The number first, so a long name can't cut it off.
        ...meters(t, color, gpus.map((g, i) => ({ name: `GPU ${i + 1} · ${g.name}`, end: drawOf(g) && `(${drawOf(g)})`, pct: g.history.at(-1) }))),
        strip(t, color, busiest),
      ]);
    }
    const which = (i) => (gpus.length > 1 ? ` · GPU ${i + 1} of ${gpus.length}` : "");
    const past = times.length > 1 ? ` · last ${span(times.at(-1) - times[0])}` : "";
    return card(t, gpus.map((g, i) => section(t, color, { title: `${g.name}${which(i)}${past}`,
      bands: g.history, count: RECENT, peaks: [], pct: g.history.at(-1), note: drawOf(g) })));
  }

  group(t, g) {
    const { error } = this.now;
    return v_flex().gap(1)
      .child(h_flex().id(`group-${g.name}`).h(GROUP).px(10).gap(6).items_center().tooltip(error ?? g.tip)
        .child(div().text_size(12).text_color(t.foreground).child(g.name))
        .when(g.badge !== null, (el) => el.child(div().px(5).rounded(4).bg(t.hover).text_size(10).text_color(t.dim).child(g.badge)))
        .child(div().flex_1())
        .when(error !== null, (el) => el.child(div().text_size(11).font_bold().text_color(t.dim).child("!"))))
      .children(g.rows.map((r) => this.row(t, r)));
  }

  // In place of the rows until there is a reading.
  message(t) {
    const text = this.now.error ?? "Measuring…", narrow = this.narrow();
    return h_flex().id("stats-message").h(GROUP).px(narrow ? 0 : 10).items_center().tooltip(text)
      .when(narrow, (el) => el.justify_center())
      .child(div().min_w(0).truncate().text_size(11).text_color(t.dim).child(narrow ? (this.now.error ? "!" : "…") : text));
  }

  // On the rail there is only room for a label over a thin bar.
  railRow(t, r) {
    return this.withCard(t, r, v_flex().id(`stat-${r.label}`).h(ROW).px(6).gap(2).justify_center()
      .when(!r.card, (el) => el.tooltip(this.now.error ?? `${r.label} ${r.pct ?? "—"}% · ${r.tip}`))
      .child(div().text_size(9).line_height(10).truncate().text_color(t.dim).child(r.label === "Memory" ? "MEM" : r.label))
      .child(this.bar(t, r.pct, 3)));
  }

  header(t) {
    const shut = folded(), narrow = this.narrow(), { host } = this.now;
    return h_flex().id("stats-toggle").h(HEADER).items_center().rounded(8).cursor_pointer().text_size(11.5).text_color(t.dim)
      .px(narrow ? 0 : 10).gap(narrow ? 2 : 8).when(narrow, (el) => el.justify_center())
      .hover((s) => s.bg(t.hover).text_color(t.foreground))
      .on_click(() => setShared(FOLDED_KEY, !shut))
      .when(!narrow, (el) => el.child(div().flex_1().min_w(0).truncate().child(host ? `Computer (${host})` : "Computer")))
      // The dot an agent list uses for an agent that needs you, in red.
      .when(shut && near(this.now.groups), (el) => el.child(div().size(7).mx(3).flex_none().rounded(4).bg(t.ansi1)))
      .child(svg(`mods/${MOD}/chevron-${shut ? "right" : "down"}.svg`).size(11).flex_none());
  }

  body(t) {
    const { groups, error, stale } = this.now;
    if (!groups.length) return this.message(t);
    const rows = this.narrow()
      ? v_flex().gap(1).children(rowsOf(groups).map((r) => this.railRow(t, r)))
      : v_flex().gap(GAP).children(groups.map((g) => this.group(t, g)));
    return rows.pb(PAD_BOTTOM).when(stale || error !== null, (el) => el.opacity(0.55));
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
