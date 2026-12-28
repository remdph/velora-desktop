//! Who is using the computer: every process, whose it is, and how to close it.

use crate::graphics::Share;
use crate::system::Process;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use velora_core::i18n::tr;
use velora_core::win::{Handle, file_description, process_path};
use velora_core::{log, process};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Security::{EqualSid, GetTokenInformation, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SC_CLOSE, WM_SYSCOMMAND};
use windows::core::BOOL;

/// What does not change while a process lives.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub path: String,
    /// The name its maker gave it, or that of its file.
    pub title: String,
    pub mine: bool,
    /// Windows stops without it.
    pub critical: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    pub about: About,
    /// Part of the whole processor, from 0 to 1.
    pub cpu: f32,
    pub memory: u64,
    pub gpu: f32,
    pub gpu_memory: u64,
    /// Bytes read and written per second.
    pub disk: f64,
    pub threads: u32,
    pub handles: u32,
    /// Those it runs, when it is a host of services.
    pub services: String,
}

fn user_of(process: HANDLE) -> Option<Vec<u64>> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let token = Handle(token);
        let mut data = vec![0u64; 32];
        let mut length = 0;
        GetTokenInformation(token.0, TokenUser, Some(data.as_mut_ptr().cast()), size_of_val(&data[..]) as u32, &mut length).ok()?;
        Some(data)
    }
}

fn sid(user: &[u64]) -> PSID {
    unsafe { (*(user.as_ptr() as *const TOKEN_USER)).User.Sid }
}

/// Remembers what was found out about each process, which means opening it.
pub struct Known {
    me: Option<Vec<u64>>,
    session: u32,
    all: HashMap<(u32, i64), About>,
    titles: HashMap<String, String>,
    services: HashMap<u32, Vec<String>>,
    before: HashMap<(u32, i64), (i64, u64)>,
}

impl Known {
    pub fn new() -> Self {
        let me = user_of(unsafe { GetCurrentProcess() });
        let session = crate::system::processes().iter().find(|p| p.pid == std::process::id()).map_or(0, |p| p.session);
        Self { me, session, all: HashMap::new(), titles: HashMap::new(), services: HashMap::new(), before: HashMap::new() }
    }

    fn find_out(&mut self, process: &Process) -> About {
        let path = process_path(process.pid).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let opened = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process.pid) }.ok().map(Handle);
        let user = opened.as_ref().and_then(|p| user_of(p.0));
        let mine = match (&user, &self.me) {
            (Some(user), Some(me)) => unsafe { EqualSid(sid(user), sid(me)) }.is_ok(),
            // It does not say. What runs in this session from outside the folder of Windows was opened by the
            // user as an administrator.
            _ => process.session == self.session && !path.is_empty() && !path.to_lowercase().starts_with(r"c:\windows\"),
        };
        let mut critical = BOOL::default();
        if let Some(process) = &opened {
            let _ = unsafe { IsProcessCritical(process.0, &mut critical) };
        }
        const NEEDED: [&str; 12] = [
            "system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe",
            "memory compression", "secure system", "lsaiso.exe", "fontdrvhost.exe",
        ];
        let critical = critical.as_bool() || NEEDED.contains(&process.name.to_lowercase().as_str());
        let title = match process.name.as_str() {
            "System" => tr("System", "Sistema").to_owned(),
            "Memory Compression" => tr("Compressed memory", "Memoria comprimida").to_owned(),
            name if path.is_empty() => name.trim_end_matches(".exe").to_owned(),
            name => {
                let describe = || file_description(&PathBuf::from(&path)).filter(|d| !d.trim().is_empty());
                let plain = || name.trim_end_matches(".exe").to_owned();
                self.titles.entry(path.clone()).or_insert_with(|| describe().unwrap_or_else(plain)).trim().to_owned()
            }
        };
        About { path, title, mine, critical }
    }

    /// Services come and go, but seldom.
    pub fn look_at_services(&mut self) {
        self.services = crate::system::services();
    }

    /// Adds to what Windows counts what each process did since the last time. `ticks` is what all the logical
    /// processors could have done meanwhile, and `seconds` the time that passed.
    pub fn rows(&mut self, all: Vec<Process>, shares: &HashMap<u32, Share>, ticks: f64, seconds: f64) -> Vec<Row> {
        let alive: HashSet<(u32, i64)> = all.iter().map(|p| (p.pid, p.created)).collect();
        self.all.retain(|key, _| alive.contains(key));
        self.before.retain(|key, _| alive.contains(key));
        let mut rows = Vec::with_capacity(all.len());
        // The first one is the time nobody uses.
        for process in all.into_iter().filter(|p| p.pid != 0) {
            let key = (process.pid, process.created);
            if !self.all.contains_key(&key) {
                let about = self.find_out(&process);
                self.all.insert(key, about);
            }
            let before = self.before.insert(key, (process.time, process.transferred));
            let (time, moved) = before.unwrap_or((process.time, process.transferred));
            let share = shares.get(&process.pid).copied().unwrap_or_default();
            rows.push(Row {
                pid: process.pid,
                parent: process.parent,
                cpu: if ticks > 0.0 { ((process.time - time) as f64 / ticks).clamp(0.0, 1.0) as f32 } else { 0.0 },
                memory: process.memory,
                gpu: share.busy,
                gpu_memory: share.memory,
                disk: if seconds > 0.0 { process.transferred.saturating_sub(moved) as f64 / seconds } else { 0.0 },
                threads: process.threads,
                handles: process.handles,
                services: self.services.get(&process.pid).map(|s| s.join(", ")).unwrap_or_default(),
                about: self.all[&key].clone(),
                name: process.name,
            });
        }
        rows
    }
}

// The list as it is shown.

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Column {
    Name,
    Cpu,
    Memory,
    Gpu,
    GpuMemory,
    Disk,
    Pid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub column: Column,
    pub descending: bool,
}

impl Order {
    /// The first click puts the greatest first, except for names.
    pub fn by(column: Column) -> Self {
        Self { column, descending: !matches!(column, Column::Name | Column::Pid) }
    }
}

/// One line: a process, or an application with several.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Stays the same between two moments.
    pub key: String,
    pub title: String,
    pub detail: String,
    pub path: String,
    pub pids: Vec<u32>,
    pub cpu: f32,
    pub memory: u64,
    pub gpu: f32,
    pub gpu_memory: u64,
    pub disk: f64,
    pub critical: bool,
    /// Inside an application that is open.
    pub inner: bool,
    pub open: bool,
}

pub struct Wanted<'a> {
    pub all: bool,
    pub group: bool,
    pub filter: &'a str,
    pub order: &'a Order,
    pub open: &'a HashSet<String>,
}

fn line(row: &Row, inner: bool) -> Line {
    // Under its application, what tells one from another.
    let detail = if row.services.is_empty() { row.name.clone() } else { row.services.clone() };
    Line {
        key: format!("p{}", row.pid),
        title: row.about.title.clone(),
        detail,
        path: row.about.path.clone(),
        pids: vec![row.pid],
        cpu: row.cpu,
        memory: row.memory,
        gpu: row.gpu,
        gpu_memory: row.gpu_memory,
        disk: row.disk,
        critical: row.about.critical,
        inner,
        open: false,
    }
}

fn sort(lines: &mut [Line], order: &Order) {
    lines.sort_by(|a, b| {
        let by = match order.column {
            Column::Name => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            Column::Cpu => a.cpu.total_cmp(&b.cpu),
            Column::Memory => a.memory.cmp(&b.memory),
            Column::Gpu => a.gpu.total_cmp(&b.gpu),
            Column::GpuMemory => a.gpu_memory.cmp(&b.gpu_memory),
            Column::Disk => a.disk.total_cmp(&b.disk),
            Column::Pid => a.pids.cmp(&b.pids),
        };
        let by = if order.descending { by.reverse() } else { by };
        // Those that do nothing keep a steady order.
        by.then_with(|| b.memory.cmp(&a.memory)).then_with(|| a.pids.cmp(&b.pids))
    });
}

/// The lines to show, in order.
pub fn lines(rows: &[Row], wanted: &Wanted) -> Vec<Line> {
    let words: Vec<String> = wanted.filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let fits = |r: &&Row| {
        let text = format!("{} {} {} {}", r.about.title, r.name, r.pid, r.services).to_lowercase();
        (wanted.all || r.about.mine) && words.iter().all(|w| text.contains(w))
    };
    let rows: Vec<&Row> = rows.iter().filter(fits).collect();
    if !wanted.group {
        let mut all: Vec<Line> = rows.into_iter().map(|r| line(r, false)).collect();
        sort(&mut all, wanted.order);
        return all;
    }
    let mut groups: HashMap<String, Vec<&Row>> = HashMap::new();
    for row in rows {
        // By program. Those that do not say where they are, one by one.
        let key = if row.about.path.is_empty() { format!("p{}", row.pid) } else { row.about.path.to_lowercase() };
        groups.entry(key).or_default().push(row);
    }
    let mut heads: Vec<Line> = Vec::new();
    let mut inside: HashMap<String, Vec<Line>> = HashMap::new();
    for (key, rows) in groups {
        if let [only] = rows[..] {
            heads.push(line(only, false));
            continue;
        }
        let mut head = line(rows[0], false);
        head.detail = rows[0].name.clone();
        head.pids = rows.iter().map(|r| r.pid).collect();
        head.cpu = rows.iter().map(|r| r.cpu).sum::<f32>().min(1.0);
        head.memory = rows.iter().map(|r| r.memory).sum();
        head.gpu = rows.iter().map(|r| r.gpu).sum::<f32>().min(1.0);
        head.gpu_memory = rows.iter().map(|r| r.gpu_memory).sum();
        head.disk = rows.iter().map(|r| r.disk).sum();
        head.critical = rows.iter().any(|r| r.about.critical);
        head.open = wanted.open.contains(&key);
        if head.open {
            let mut parts: Vec<Line> = rows.into_iter().map(|r| line(r, true)).collect();
            sort(&mut parts, wanted.order);
            inside.insert(key.clone(), parts);
        }
        head.key = key;
        heads.push(head);
    }
    sort(&mut heads, wanted.order);
    let mut all = Vec::with_capacity(heads.len());
    for head in heads {
        let parts = inside.remove(&head.key);
        all.push(head);
        all.extend(parts.into_iter().flatten());
    }
    all
}

/// Leaves lines where they were, with their new values. New ones go last. Used while the pointer is on the
/// list: nothing should move under a finger about to click.
pub fn keep_places(lines: &mut [Line], before: &[String]) {
    let place: HashMap<&str, usize> = before.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
    lines.sort_by_key(|l| place.get(l.key.as_str()).copied().unwrap_or(usize::MAX));
}

// Closing.

#[derive(Debug, PartialEq)]
pub enum Ended {
    Done,
    /// It belongs to somebody with more rights.
    Refused(Vec<u32>),
}

/// Asks the windows of some processes to close, so that they can save. Returns whether there were any.
pub fn ask_to_close(pids: &[u32]) -> bool {
    let windows: Vec<HWND> =
        velora_core::tasks::app_windows().into_iter().filter(|h| pids.contains(&velora_core::win::window_pid(*h))).collect();
    for hwnd in &windows {
        let _ = unsafe { PostMessageW(Some(*hwnd), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
    }
    !windows.is_empty()
}

/// Ends processes at once. What they had not saved is lost.
pub fn end(pids: &[u32]) -> Ended {
    let mut refused = Vec::new();
    for pid in pids {
        let ended = unsafe { OpenProcess(PROCESS_TERMINATE, false, *pid).map(Handle).and_then(|p| TerminateProcess(p.0, 1)) };
        if let Err(e) = ended {
            log!("end {pid}: {e}");
            // One that has already gone is not a problem.
            if process_path(*pid).is_some() || unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *pid) }.map(Handle).is_ok() {
                refused.push(*pid);
            }
        }
    }
    if refused.is_empty() { Ended::Done } else { Ended::Refused(refused) }
}

/// The same, once Windows asks the user for permission.
pub fn end_as_administrator(pids: &[u32]) -> bool {
    let list: String = pids.iter().map(|p| format!(" /PID {p}")).collect();
    process::run_as_administrator("taskkill.exe", &format!("/F{list}"))
}

/// A process and everything it started, the innermost first.
pub fn tree(rows: &[Row], root: u32) -> Vec<u32> {
    let (mut found, mut next) = (vec![root], 0);
    while next < found.len() {
        let parent = found[next];
        // Numbers are used again, so a parent may be younger than its child: only once each.
        let children: Vec<u32> = rows.iter().filter(|r| r.parent == parent && !found.contains(&r.pid)).map(|r| r.pid).collect();
        found.extend(children);
        next += 1;
    }
    found.reverse();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: u32, title: &str, cpu: f32, memory: u64, mine: bool) -> Row {
        let about = About { path: format!(r"C:\{title}.exe"), title: title.into(), mine, critical: false };
        Row { pid, parent: pid / 10, name: format!("{title}.exe"), about, cpu, memory, ..Default::default() }
    }

    fn sample() -> Vec<Row> {
        vec![row(1, "Chrome", 0.1, 50, true), row(12, "Chrome", 0.2, 10, true), row(3, "Bloc", 0.0, 90, true), row(4, "Svc", 0.9, 5, false)]
    }

    fn shown(rows: &[Row], all: bool, group: bool, filter: &str, order: Order, open: &[&str]) -> Vec<String> {
        let open = open.iter().map(|o| o.to_string()).collect();
        let wanted = Wanted { all, group, filter, order: &order, open: &open };
        lines(rows, &wanted).iter().map(|l| format!("{}{}:{}", if l.inner { "-" } else { "" }, l.title, l.pids.len())).collect()
    }

    #[test]
    fn at_first_only_those_of_the_user_grouped_by_application() {
        let rows = sample();
        assert_eq!(shown(&rows, false, true, "", Order::by(Column::Cpu), &[]), ["Chrome:2", "Bloc:1"]);
        assert_eq!(shown(&rows, true, true, "", Order::by(Column::Cpu), &[]), ["Svc:1", "Chrome:2", "Bloc:1"]);
        assert_eq!(shown(&rows, false, true, "", Order::by(Column::Memory), &[]), ["Bloc:1", "Chrome:2"]);
        assert_eq!(shown(&rows, false, true, "", Order::by(Column::Name), &[]), ["Bloc:1", "Chrome:2"]);
        assert_eq!(shown(&rows, false, true, "", Order::by(Column::Cpu), &[r"c:\chrome.exe"]), ["Chrome:2", "-Chrome:1", "-Chrome:1", "Bloc:1"]);
        assert_eq!(shown(&rows, true, false, "chr 12", Order::by(Column::Pid), &[]), ["Chrome:1"]);
    }

    #[test]
    fn applications_add_up() {
        let order = Order::by(Column::Cpu);
        let open = HashSet::new();
        let all = lines(&sample(), &Wanted { all: false, group: true, filter: "", order: &order, open: &open });
        assert!((all[0].cpu - 0.3).abs() < 1e-6 && all[0].memory == 60);
    }

    #[test]
    fn nothing_moves_under_the_pointer() {
        let order = Order::by(Column::Cpu);
        let open = HashSet::new();
        let mut now = lines(&sample(), &Wanted { all: true, group: false, filter: "", order: &order, open: &open });
        keep_places(&mut now, &["p3".into(), "p1".into(), "p12".into()]);
        assert_eq!(now.iter().map(|l| l.pids[0]).collect::<Vec<_>>(), [3, 1, 12, 4]);
    }

    #[test]
    fn a_tree_ends_from_the_leaves() {
        // 12 was started by 1, and 125 by 12.
        let mut rows = sample();
        rows.push(row(125, "Hijo", 0.0, 1, true));
        assert_eq!(tree(&rows, 1), [125, 12, 1]);
        assert_eq!(tree(&rows, 3), [3]);
    }

    #[test]
    fn a_program_of_ours_is_seen_and_can_be_ended() {
        use std::os::windows::process::CommandExt;
        const HIDDEN: u32 = 0x0800_0000;
        let mut child = std::process::Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).creation_flags(HIDDEN).spawn().unwrap();
        let mut known = Known::new();
        let rows = known.rows(crate::system::processes(), &HashMap::new(), 1.0, 1.0);
        let mine = rows.iter().filter(|r| r.about.mine).count();
        println!("PROCESOS {} en total, {mine} del usuario", rows.len());
        for r in rows.iter().filter(|r| !r.about.mine && r.about.path.is_empty()).take(6) {
            println!("PROCESOS sin datos: {} {}", r.pid, r.name);
        }
        let found = rows.iter().find(|r| r.pid == child.id()).unwrap();
        assert!(found.about.mine && !found.about.critical && found.about.path.to_lowercase().ends_with("ping.exe"));
        assert!(rows.iter().find(|r| r.name == "csrss.exe").is_some_and(|r| r.about.critical && !r.about.mine));
        assert_eq!(end(&[child.id()]), Ended::Done);
        assert!(!child.wait().unwrap().success());
    }
}
