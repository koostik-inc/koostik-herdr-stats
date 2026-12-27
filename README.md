# herdr-stats

CPU, memory, GPU and disk use as horizontal bars in the left sidebar of the
[Herdr desktop app](https://github.com/herdrdev/herdr-app) on Windows.

```
Computer                         v
System  128 GB
CPU     ██░░░░░░░░░░   12%
Memory  █░░░░░░░░░░░    8%  10.3 GB
GPU     ░░░░░░░░░░░░    4%
Disks  1.8 TB
C:      ██░░░░░░░░░░   17%   155 GB
D:      ░░░░░░░░░░░░    0%   2.5 GB
```

- Refreshes about every two to three seconds, and pauses while the window is minimized or hidden.
- Bars and percentages are green, yellow from 75% and red from 90%, in the theme's own colors.
- The right-hand column is the space used, and the badges are total memory and disk capacity. Hover a row for what is free.
- Rest the pointer on CPU for a card with its name, an equalizer band for each core and the recent past, or on GPU for one
  with each graphics card's last readings. The GPU bar is the busiest card, and a core is as busy as its busiest thread.
- Click the header to fold the panel. Folded, a red dot means something is at 75% or more.
- Disk bars show space used, one per fixed drive.
- With the sidebar folded to a rail, each row shrinks to a label over a thin bar.

The look follows [claude-usage](https://github.com/victor-falcon/herdr-mods/tree/main/claude-usage)
by Víctor Falcón, and the cards [herdr-vitals](https://github.com/mrolafsson/herdr-vitals)
by Hjortur Stefan Olafsson (both MIT, see `THIRD-PARTY.txt`).

## Install

With the Herdr app open:

```powershell
cargo build --release
.\target\release\herdr-stats.exe install
```

Herdr rewrites the layouts it ships on every start, so `install` clones the one
you are using (`main` becomes `main-stats`), switches to the clone and adds the
bars above the sidebar's footer. A layout of your own is edited in place.
Run `install` again after rebuilding to update.

To remove the bars, run `.\target\release\herdr-stats.exe uninstall`. The cloned
layout stays, in case you have changed it; `ctrl-shift-l` switches layouts.

## How it works

The app only loads JavaScript mods, so there are two parts:

- `src/`: the Rust program. `herdr-stats sample` prints one reading as JSON;
  `install` and `uninstall` manage the app's files.
- `mod/`: the view, embedded in the program. It runs `sample` and draws the bars.

CPU comes from `GetSystemTimes`, its cores from the `Processor Information` counters, memory from `GlobalMemoryStatusEx`, disks from
`GetDiskFreeSpaceExW`. GPU comes from the `GPU Engine` performance counters
that Task Manager reads, so NVIDIA, AMD and Intel all work. It shows the busiest
engine of the busiest GPU. DXGI gives the GPUs' names and tells real ones from
Windows' software renderer, which is left out.
