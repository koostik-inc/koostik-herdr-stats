# Computer stats

A quiet panel at the bottom of Herdr's left sidebar that shows how hard the computer is working: processor, memory, graphics and every built-in disk, each as a thin horizontal bar with its percentage. Rest the pointer on CPU or GPU and a card opens beside the sidebar with a hi-fi style equalizer. Select a space on another machine and the panel shows that machine instead.

![Computer stats](preview.png)

With the CPU card open, drawn by the mod's own code with example numbers:

![The panel with the CPU card open](preview-cpu.png)

## What you see

A block in the `sidebar` column, directly above `sidebar-footer`, as wide as the sidebar and exactly as tall as its content. All colors come from the theme by name, so it suits any theme. Text is the app's own font. The panel has 8px side padding, 6px above and 4px below.

Top to bottom, on a sidebar at least 160px wide:

1. **Header**, 26px, 11.5px `dim` text: `Computer (name)`, with a Lucide chevron (11px, down when open, right when folded) at the right end. The name is this computer's host name without its domain, or the name Herdr gives another machine. It reads just `Computer` until the first reading gives the name. A long name is cut off with an ellipsis.
2. **System**, a 22px group title in 12px `foreground`, with a badge (10px `dim` on `hover`, radius 4) holding total memory, such as `128 GB`.
3. Rows **CPU**, **Memory** and **GPU**, 20px each, 1px apart, 11px text. Left to right, with 8px gaps: label (44px, `dim`), bar (fills the rest, 4px tall, fully rounded, `border` track), percentage (30px, right-aligned, in the bar's color), note (46px, right-aligned, 10.5px `dim`). Only Memory has a note here: the space used, such as `15.2 GB`. A computer whose GPU can't be read shows `—` and an empty bar.
4. **Disks**, another group title 6px below, with a badge of total capacity, such as `1.8 TB`.
5. One row per built-in disk, labelled `C:`, `/`, `/home`, or `data` for `/mnt/data` (`a/data` for `/mnt/a/data` if another ends alike), with the space used as its note.

Bars and percentages are `ansi2` (green), `ansi3` (yellow) from 75% and `ansi1` (red) from 90%.

Sizes are in units of 1024: one decimal below 100 GB, none above, and TB with one decimal from 1000 GB.

**On the rail** (sidebar narrower than 160px) the group titles, notes and percentages go. Each 20px row is a 9px label over a 3px bar, Memory becomes `MEM`, and the header is only the chevron.

**The cards** open to the right of the sidebar, vertically centered on the row: 480px wide, 16px padding, radius 10, `popover` background, 1px `border`, medium shadow, 12px left clearance.

- **CPU**: a title line (pulse icon, `AMD RYZEN THREADRIPPER 2950X · 16 CORES` in 10.5px semibold capitals, a hairline to the edge). Below it an equalizer with one band per physical core: 16 segments of 5px with 2px gaps, green for the lowest 10, yellow for the next 4, red for the top 2, unlit ones in faint `border`, and a faint peak segment above each band. To its right the percentage in 30px JetBrains Mono, as in `48%`, and `top core 42%`, with the temperature such as `43 °C` on a line of its own under that, in the same style, where the system gives one. Under both, a 28px strip of 3px columns: the last 112 readings, oldest first. Above 48 cores, neighbors share a band, which shows the busiest of them. With two processors each has its own title (`· CPU 1 OF 2 · 32 CORES`), equalizer and percentage, over one strip for both. With more, there is one title (`· 4 CPUS`) and a 22px line for each: `CPU 1 · 16 cores · 43 °C`, a meter of 12 segments or more, and the percentage in the same color as the meter. The longest line decides: extra segments (9px each) take up half the space it would leave before a 12-segment meter, and all lines get the same number.
- **GPU**: the same title and equalizer for each GPU, but the bands are its last 20 readings, since no system reports the load of a GPU's own cores. The title ends in how long they span, such as `· last 42 seconds`. Under the percentage, as in `48%`, is `254 W · 75 °C`, or as much of it as the driver gives. With two GPUs, each title also says `· GPU 1 OF 2`. With more, there is one title (`3 GPUS`) and a line for each, as for processors, over a strip of the busiest GPU's last 112 readings. Each line has the GPU's number and name, as in `GPU 1 · Quadro RTX 8000 (254 W · 75 °C)`; a name too long is cut, but not the number before it or the brackets after it.

![Left, the CPU card with two processors. Right, the GPU card with four GPUs](preview-multi.png)

*Left: two processors. Right: four GPUs. Drawn by the mod's own code with example numbers.*

## How it behaves

- **Agent statuses:** it shows nothing about agents. Working, blocked, done and idle look the same here.
- **Readings:** each measures for 1 second, then rests for 1 second, so numbers change about every two to three seconds. It takes none while the window is hidden or minimized. After a failure it waits 10 seconds.
- **Click the header** to fold the panel to that one line, or open it again. The choice is saved and shared by every copy. Folded, a 7px `ansi1` dot shows before the chevron while anything is at 75% or more.
- **Hover** lights the header and the CPU and GPU rows with `hover`. Resting 250ms on CPU or GPU opens its card, which keeps updating and closes 100ms after the pointer leaves. Memory and disk rows have a tooltip instead: `Disk C: 152 GB of 930 GB used, 778 GB free`.
- **Selecting a space on another machine** changes the header within 250ms and the numbers once that machine answers. Only the shown machine is measured. Its earlier readings are kept, and are dimmed to 55% opacity until a new one arrives.
- **Before a first reading** one line replaces the rows: `Measuring…`, `Not installed on this machine`, `Can't reach <machine>`, or the error's own text. If a later reading fails, the old numbers stay, dimmed, with a `!` on the group titles and the reason in their tooltips.
- **Motion:** none of its own. Bars and bands jump to their new values. An equalizer peak holds for two readings and then falls one segment a reading.
- **Keys:** none, so there is no `keys.json`.

## Built from

**Layout.** One block, added to the `sidebar` column of a layout of the person's own:

```json
{ "id": "koostik-stats", "type": "block", "size": { "px": 96 }, "content": { "mod": "koostik-stats" } }
```

The mod corrects `px` itself. It takes no `props`, uses no shipped mods, and has `"place": "none"` in `mod.json`, so it appears only where a layout puts it.

**The mod**, `mods/koostik-stats/`:

- `main.js`: the panel, polling and machine switching. One `View` class.
- `card.js`: the equalizer, strip, meter and card.
- `labels.js`: the disks' short names.
- `chevron-down.svg`, `chevron-right.svg` (Lucide) and `pulse.svg`.
- `herdr-stats.exe` (`herdr-stats` on Linux and macOS): the sampler, built from `src/` and not in the repo.

From `herdr` it uses `appHome`, `checking`, `exec`, `layout`, `machines`, `run`, `setShared`, `shared`, `spaces`, `theme` and `window`; from `gpui-base`, `h_flex`, `v_flex` and `HoverCard`. Its one command is `layout.resize {id, px}`. Its one shared key is `koostik-stats.folded`.

**Programs it runs.** `herdr-stats sample 1000`, on this computer or, with `exec(..., {on: machine})`, the copy installed on another. There it goes through `sh -c`, or `cmd /c` if `sh` can't start. The sampler itself runs `nvidia-smi` on Windows and Linux, and `/usr/sbin/ioreg` on macOS. Nothing uses the network apart from Herdr's own connection to your machines and LibreHardwareMonitor on the same computer, and nothing needs administrator rights.

**The sampler** is a small Rust program (crates: `serde`, `serde_json`, `libc`, `windows`, `windows-sys`). `sample [ms]` prints one line of JSON. Percentages are 0 to 100 and sizes are bytes:

```json
{"host":"studio","cpu_name":"AMD Ryzen Threadripper 2950X","cpu":3.6,"cores":[1.8,26.7],
 "processors":[{"pct":3.6,"cores":2,"temp":43.0}], "mem":{"used":16320875725,"total":137304055808},"gpus":[{"name":"NVIDIA GeForce RTX 3090","pct":3.0,"watts":30.6,"temp":49.0}],
 "disks":[{"name":"C:","used":165854552064,"total":998955282432}]}
```

| | Windows | Linux | macOS |
|---|---|---|---|
| CPU | `GetSystemTimes` | `/proc/stat` | `host_processor_info` |
| Cores | `Processor Information` counters, grouped with `GetLogicalProcessorInformationEx` | `/proc/stat`, grouped by `thread_siblings_list` | `host_processor_info`, grouped by `hw.physicalcpu` |
| Processors | `RelationProcessorPackage` | `physical_package_id` | always one |
| CPU temperature | LibreHardwareMonitor's `data.json`, if it runs | `/sys/class/hwmon`: `coretemp`, `k10temp`, `zenpower`, `cpu_thermal` | Apple silicon: average of the SMC's `Te??` and `Tp??` sensors |
| Memory | `GlobalMemoryStatusEx` | `MemTotal` less `MemAvailable` | `host_statistics64`: app, wired and compressed |
| GPU | `GPU Engine` counters, names from DXGI | `nvidia-smi`; `gpu_busy_percent` for `amdgpu` | `Device Utilization %` from `ioreg` |
| GPU watts, temperature | `nvidia-smi`, matched by PCI address (not on battery); else temperature only, from `D3DKMTQueryAdapterInfo` | `nvidia-smi`; `hwmon` files for `amdgpu` | Apple silicon: IOReport's `GPU Energy`, the SMC's `Tg??` sensors |
| Disks | fixed drives, `GetDiskFreeSpaceExW` | `/proc/self/mountinfo` and `statvfs` | `statfs` of `/` |

A core is as busy as its busiest thread. `cores` lists one processor's after another's, and each entry of `processors` says how many are its own. `temp` is in degrees Celsius, and absent where the system gives none, as are a GPU's `watts` and `temp`. The GPU row is the busiest GPU, and on Windows a GPU is as busy as its busiest engine, summed over processes.

**Installing this build.** With Herdr open, run `cargo run --release -- install` in this folder. It copies the mod and the sampler, clones the shown layout if it is one Herdr ships (`main` becomes `main-stats`), adds the block and switches to it. `uninstall` takes the block and the mod out again. To do it by hand: `cargo build --release`, copy `mods/koostik-stats/` to Herdr's `mods/`, put the built program inside it, and add the block above. On Linux and macOS also change `herdr-stats.exe` to `herdr-stats` in the copied `main.js`.

**Credits.** The panel's look follows claude-usage by Víctor Falcón, and the cards follow herdr-vitals by Hjortur Stefan Olafsson. Both are MIT; keep `THIRD-PARTY.txt` with any copy.

## Watch out

- **Mods are JavaScript only.** Rust can't draw in the app, so it has to be a separate program that the mod runs. Copying the mod folder without building the program gives a panel with only an error in it.
- **Herdr rewrites `main`, `terminals` and `win98` on every start.** A block added to those disappears. Clone first.
- **A redraw repaints the whole window.** Call `cx.notify()` only when something on screen changed, not on every reading.
- **Drawing can't start work, and `cx` can't be kept.** A 250ms timer started in `init` compares the selected space's machine with the one being measured. Number each polling loop, or the old one keeps running after a switch, and a late answer must land in its own machine's record.
- **The block doesn't size itself.** Work the height out from fixed row sizes and call `layout.resize` only when it differs, or it loops.
- **Load is a difference between two readings.** CPU times and Windows' counters need one at each end of the period. A single one gives nonsense or zero.
- **Virtual machines often report a processor for every core.** When each has just one core, treat them all as one.
- **Windows puts more than 64 threads in several groups**, and `GetSystemTimes` may cover only one. Average the threads then.
- **Windows counts its software renderer as a GPU.** Leave out DXGI adapters flagged as software.
- **On Linux, reading a sleeping laptop GPU wakes it.** Check `power/runtime_status` first and show 0%.
- **On Linux, one disk can be mounted many times** (btrfs, bind mounts). List each once, at its shortest path, without loop devices, `/boot` or removable drives. A ZFS dataset only counts what it holds itself, so add up the mounted ones of a pool.
- **On Windows, `subst` gives a folder a drive letter,** which passes for a fixed drive. `QueryDosDeviceW` tells them apart.
- **Replacing the sampler while it runs:** Windows locks the file, and macOS kills a program whose file is overwritten. Copy beside it, then rename.
- **Other machines** need the mod installed too, in Herdr's usual folder. Commands there start in the home folder without a shell, and the system isn't known, so try `sh` and then `cmd`. Exit code 127 means not installed.
- **Windows has no CPU temperature for ordinary programs.** Tools that show it install a driver. Its ACPI thermal zones are often missing, or measure something else, so don't pass them off as the processor's. Ask LibreHardwareMonitor's web server (`http://127.0.0.1:8085/data.json`, off by default; port in the `.config` beside the program), and only while `LibreHardwareMonitor.exe` runs. WMI is gone since its 0.9.5. Its values are text, in °C or °F as its user chose.
- **Apple doesn't document its temperature sensors.** The SMC (`AppleSMC` in IOKit) can be read without rights, but the names differ between chips. Leave out readings of 0, from sleeping cores, and show nothing if there is no `Tp` sensor. Tested only on an M4 Max.
- **Limits:** Intel GPUs on Linux, and NVIDIA cards on `nouveau`, aren't read. macOS shows only the built-in disk, Windows only drives with a letter. Several processors or GPUs were tested on a real Linux server, but only with simulated readings on Windows. AMD on Linux, processor temperature included, was tested with simulated files, not a real card, and Intel Macs only by compiling. The panel hasn't been seen in Herdr on a Linux desktop.
- It assumes a layout with a column whose id is `sidebar`. The installer refuses one without it.

## Done when

- `herdr-stats sample` prints one line of JSON in a little over a second, and its memory and disk figures agree with the system's own tools.
- `herdr-app status` lists no error that names `koostik-stats`.
- The panel sits above the sidebar's footer, with no gap below its last row and nothing cut off, and shows one row for each built-in disk.
- The header reads `Computer (<this computer's name>)` within a few seconds.
- With one program keeping a single thread busy, one band of the CPU card is nearly full while the CPU row stays low.
- Resting the pointer on CPU or GPU opens its card, and moving away closes it.
- Clicking the header folds the panel to one line, and it is still folded after Herdr restarts.
- Selecting a space on another machine that has the mod changes the name and the numbers. One without it shows `Not installed on this machine`.
- Narrowing the sidebar below 160px leaves small labels over bars.
- After `uninstall`, no layout contains `koostik-stats` and the mod's folder is gone.
