# Velora Monitor

Resource monitor: a summary of the whole computer and one page each for CPU, GPU, memory and disk, with the processes that use them.

`velora-monitor.exe [summary|cpu|gpu|memory|disk]`

| File | What it does |
| --- | --- |
| `window.rs` | The window: keyboard, mouse, each process's menu and confirmations before closing |
| `pages.rs` | What each page shows |
| `sample.rs` | The thread that measures, and how often |
| `system.rs` | Processes, cores, memory, RAM modules and services |
| `graphics.rs`, `counters.rs` | Usage of each graphics card and of each process on it |
| `disks.rs` | Activity, temperature and space of each disk |
| `sensors.rs` | Processor temperature |
| `processes.rs` | Groups, sorts, filters and closes processes |
| `history.rs`, `words.rs` | What the graphs draw, and numbers with their units |

## Where each figure comes from

| Figure | Source |
| --- | --- |
| Processes and CPU | `NtQuerySystemInformation` |
| GPU | Windows performance counters. Power draw, fan and clock speeds only on NVIDIA (NVML) |
| GPU temperature | The card's driver, any brand |
| Disk temperature | Windows, on disks that report it |
| CPU temperature | HWiNFO or Core Temp if they are running, or the motherboard's thermal zone if there is one |

Windows does not give programs the processor temperature: reading it requires a kernel driver, and Velora installs none. If there is no source, the page says so instead of showing a made-up number.

The "Disk" column of each process counts everything it reads and writes in files, including what Windows serves from memory.
