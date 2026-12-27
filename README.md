# herdr-stats

CPU, memory, GPU and disk use as horizontal bars in the left sidebar of the
[Herdr desktop app](https://github.com/herdrdev/herdr-app), on Windows, Linux and macOS.
Select a space on another machine, and the panel shows that machine instead.

<img src="preview.png" width="400" alt="The panel: CPU, memory, GPU and two disks, each a bar with its percentage">

## What it shows

- **Bars** for CPU, memory, GPU and each built-in disk. They are green, yellow from 75% and red from 90%, in the theme's
  own colors. The right-hand column is the space used, and the badges are total memory and disk capacity.
- **Details on hover.** Rest the pointer on CPU for a card with the processor's name, an equalizer band for each core and
  the recent past, or on GPU for one with each graphics card's last readings. Memory and disks show what is free.
- **Several processors or GPUs.** Each gets its own equalizer, or a line of its own when there are more than two. Above 48
  cores in one processor, neighbors share a band, which shows the busiest of them.
- **GPU watts and temperature**, where the driver gives them. They are under the GPU's number, or with more than two GPUs
  after each name, as in `Quadro RTX 8000 (254 W · 75 °C)`.
- **CPU temperature**, in °C, under the top core on Linux and Apple silicon Macs, and on Windows with
  [LibreHardwareMonitor](#cpu-temperature-on-windows). Otherwise the line is left out.
- **The machine's name** beside the title, as in `Computer (studio)`.
- **Folding.** Click the header to fold the panel to one line. Folded, a red dot means something is at 75% or more.
  With the sidebar itself folded to a rail, each row shrinks to a label over a thin bar.

<img src="preview-cpu.png" width="780" alt="The panel with the CPU card open: a band for each of 16 cores, the total and the recent past">

*The CPU card, drawn by the mod's own code with example numbers.*

![Left, the CPU card with two processors. Right, the GPU card with four GPUs](preview-multi.png)

*Left: two processors. Right: four GPUs. Drawn by the mod's own code with example numbers.*

Readings refresh about every two to three seconds, and pause while the window is minimized or hidden.

The CPU bar is all processors together, the GPU bar is the busiest card, and a core is as busy as its busiest thread. Disks are the fixed drives on Windows and the
built-in disk on a Mac. On Linux they are the built-in disks, by where they are mounted; removable and network drives,
`/boot` and read-only images are left out.

## Install

You need the Herdr desktop app, open, and [Rust](https://rustup.rs). In this folder:

```
cargo run --release -- install
```

Herdr rewrites the layouts it ships on every start, so `install` clones the one you are using (`main` becomes
`main-stats`), switches to the clone and adds the panel above the sidebar's footer. A layout of your own is edited in
place. To update, run the same command again.

To remove the panel:

```
cargo run --release -- uninstall
```

The cloned layout stays, in case you have changed it; `ctrl-shift-l` switches layouts.

## CPU temperature on Windows

Windows doesn't give programs the CPU's temperature. If
[LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) is running, the panel gets it from
there. Turn on its web server first, with **Options > Remote Web Server > Run**, and leave the program open. A port
changed there is found by itself after LibreHardwareMonitor has been closed once, which is when it saves its settings.

That server can also be reached from your network if your firewall lets it, and it can control fans. The panel can't read it
when it has a password, so block its port (8085) from other computers in Windows' firewall instead.

## Other machines

The panel follows the selected space. To see another machine's load, install the plugin there too, in Herdr's usual folder.
Only the shown machine is measured. The others keep their last readings, which are dimmed until a new one arrives.

In place of the bars you may see:

- **Not installed on this machine:** run `install` there, with Herdr open.
- **Can't reach** a machine: Herdr has no connection to it.

## How it works

The app only loads JavaScript mods, so there are two parts:

- `src/`: the Rust program. `herdr-stats sample` prints one reading as JSON; `install` and `uninstall` manage the app's
  files.
- `mods/koostik-stats/`: the view, embedded in the program. It runs `sample` and draws the bars.

Neither uses the network, apart from Herdr's own connection to your machines and LibreHardwareMonitor on the same computer, or needs administrator rights.
[`RECIPE.md`](RECIPE.md) describes the whole mod, for building it from scratch.

Each system has its own reader in `src/stats/`:

- **Windows:** CPU comes from `GetSystemTimes`, its cores from the `Processor Information` counters, memory from
  `GlobalMemoryStatusEx`, disks from `GetDiskFreeSpaceExW`. GPU comes from the `GPU Engine` performance counters that
  Task Manager reads, so NVIDIA, AMD and Intel all work. It shows the busiest engine of the busiest GPU. DXGI gives the
  GPUs' names and tells real ones from Windows' software renderer, which is left out. The CPU's temperature comes from
  LibreHardwareMonitor's `data.json`, if that program is running. GPU temperatures come from the graphics driver, and
  watts, for NVIDIA only, from `nvidia-smi`. That one is not asked on battery, so a laptop's GPU can sleep.
- **Linux:** CPU and its cores come from `/proc/stat`, its temperature from the `coretemp`, `k10temp`, `zenpower` or
  `cpu_thermal` sensors in `/sys/class/hwmon`, memory from `/proc/meminfo`, disks from `/proc/self/mountinfo`
  and `statvfs`. NVIDIA GPUs come from `nvidia-smi`, which is part of NVIDIA's driver, and AMD ones from the `amdgpu`
  driver's `gpu_busy_percent` and `hwmon` files. Intel GPUs, and cards on the `nouveau` or `radeon` drivers, are not read. A GPU that is
  powered down is left asleep and shown at 0%.
- **macOS:** CPU and its cores come from `host_processor_info`, memory from `host_statistics64` (counted as Activity
  Monitor does), the disk from `statfs`. On Apple silicon, the CPU's temperature is the average of its cores' sensors in
  the System Management Controller, which Apple doesn't document. The GPU's is there too, and its watts come from the IOReport library, just as undocumented. What can't be found is left out. GPU comes from `ioreg`, which has it for Apple silicon and most Intel Macs.

Not tested: Windows computers with several processors or GPUs other than with simulated readings, a real LibreHardwareMonitor (only a stand-in for its server), AMD and Intel GPUs' temperature on Windows, AMD processors' temperature, that of Macs other than an M4 Max, and AMD cards on Linux other than with simulated files, Intel Macs, and the panel in Herdr on a Linux desktop.

## License

MIT, see [`LICENSE`](LICENSE).

The panel's look follows [claude-usage](https://github.com/victor-falcon/herdr-mods/tree/main/claude-usage) by Víctor
Falcón, and the cards [herdr-vitals](https://github.com/mrolafsson/herdr-vitals) by Hjortur Stefan Olafsson. Both are MIT
too, see [`THIRD-PARTY.txt`](THIRD-PARTY.txt).
