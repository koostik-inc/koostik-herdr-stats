// The card shown while the pointer rests on CPU or GPU: an equalizer, a big
// number and the recent past. The look is herdr-vitals' by Hjortur Stefan
// Olafsson (MIT, see THIRD-PARTY.txt in the repo).
import { div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";

const MONO = "JetBrains Mono"; // ships with Herdr
const WIDTH = 480, PAD = 16, INNER = WIDTH - PAD * 2;
const SEGMENTS = 16, SEG_H = 5, SEG_GAP = 2;
const WARN_SEG = 10, HOT_SEG = 14; // where a band turns yellow and red
const MAX_BANDS = 48; // more cores than this share bands, which then show their busiest
const PEAK_HOLD = 2; // readings a peak holds before it falls
const NUMBER_W = 78;
const METER_SEGMENTS = 12;

export const HISTORY = Math.floor(INNER / 4); // the strip: a 3px column a reading
export const RECENT = 20; // bands for something without parts of its own: its last readings

const faint = (color, alpha) => (/^#[0-9a-f]{6}$/i.test(color ?? "") ? color + Math.round(alpha * 255).toString(16).padStart(2, "0") : color);
const litOf = (pct, segments) => Math.round((Math.max(0, Math.min(100, pct)) / 100) * segments);

export function bandsOf(cores) {
  const per = Math.ceil(cores.length / MAX_BANDS);
  const bands = [];
  for (let i = 0; i < cores.length; i += per) bands.push(Math.max(...cores.slice(i, i + per)));
  return bands;
}

// Each band's peak after a reading: held a moment, then falling a segment at a time.
export function nextPeaks(peaks, bands) {
  return bands.map((pct, i) => {
    const lit = litOf(pct, SEGMENTS), peak = peaks[i] ?? { at: 0, hold: 0 };
    if (lit >= peak.at) return { at: lit, hold: PEAK_HOLD };
    if (peak.hold > 0) return { at: peak.at, hold: peak.hold - 1 };
    return { at: Math.max(lit, peak.at - 1), hold: 0 };
  });
}

function equalizer(t, bands, peaks, count) {
  const gap = 3, width = INNER - NUMBER_W - 14;
  const w = Math.max(4, Math.floor((width - gap * (count - 1)) / count));
  const unlit = faint(t.border, 0.45);
  const at = (s) => (s >= HOT_SEG ? t.ansi1 : s >= WARN_SEG ? t.ansi3 : t.ansi2);
  return h_flex().flex_1().items_end().gap(gap).h(SEGMENTS * (SEG_H + SEG_GAP)).children(Array.from({ length: count }, (_, b) => {
    const lit = bands[b] === undefined ? 0 : litOf(bands[b], SEGMENTS), peak = peaks[b]?.at ?? 0;
    return v_flex().flex_none().w(w).gap(SEG_GAP).children(Array.from({ length: SEGMENTS }, (_, k) => {
      const s = SEGMENTS - 1 - k; // top first
      return div().w_full().h(SEG_H).rounded(1.5).bg(s < lit ? at(s) : peak > 0 && s === peak - 1 ? faint(at(s), 0.4) : unlit);
    }));
  }));
}

export function title(t, text) {
  return h_flex().flex_none().gap(6).items_center()
    .child(svg("mods/koostik-stats/pulse.svg").size(12).flex_none().text_color(t.dim))
    .child(div().text_size(10.5).font_semibold().text_color(t.dim).child(text.toUpperCase()))
    .child(div().flex_1().h(1).bg(t.border));
}

// One equalizer beside its number. `s`: { title, bands, count, peaks, pct, note, temp }.
export function section(t, color, s) {
  return v_flex().flex_none().gap(8)
    .child(title(t, s.title))
    .child(h_flex().flex_none().gap(14).items_end()
      .child(equalizer(t, s.bands, s.peaks, s.count))
      .child(v_flex().flex_none().w(NUMBER_W).gap(2).items_end()
        .child(div().text_size(30).font_semibold().font_family(MONO).text_color(color(t, s.pct)).child(`${s.pct}%`))
        .when(Boolean(s.note), (el) => el.child(div().text_size(10.5).text_color(t.dim).child(s.note)))
        .when(Boolean(s.temp), (el) => el.child(div().text_size(10.5).text_color(t.dim).child(s.temp)))));
}

export function strip(t, color, history) {
  return h_flex().flex_none().h(28).items_end().gap(1).children(history.map((pct) =>
    div().flex_none().w(3).h(Math.max(1, Math.round(0.28 * pct))).rounded(1).bg(color(t, pct))));
}

// A line for when there are too many to give each an equalizer.
// `end` follows the name, and stays whole when a long name is cut.
export function meter(t, color, name, pct, end = "") {
  const lit = litOf(pct, METER_SEGMENTS), unlit = faint(t.border, 0.45);
  return h_flex().flex_none().gap(10).items_center().h(22)
    .child(h_flex().flex_1().min_w(0).gap(4).text_size(11.5).text_color(t.dim)
      .child(div().min_w(0).truncate().child(name))
      .when(Boolean(end), (el) => el.child(div().flex_none().child(end))))
    .child(h_flex().flex_none().gap(2).h(10).children(Array.from({ length: METER_SEGMENTS }, (_, i) =>
      div().flex_none().w(7).h_full().rounded(1.5).bg(i < lit ? color(t, pct) : unlit))))
    .child(h_flex().flex_none().w(40).justify_end().text_size(11.5).font_family(MONO).text_color(t.foreground).child(`${pct}%`));
}

// The left padding keeps the card clear of the sidebar's edge.
export function card(t, sections) {
  return div().pl(12).child(v_flex().w(WIDTH).p(PAD).gap(12).rounded(10).border_1().border_color(t.border).bg(t.popover).shadow_md()
    .text_color(t.foreground).children(sections));
}
