//! Where the work is done, so that the window never waits: one thread for PDFs, which draws what is being looked at
//! first, and two more for pictures and files.
//!
//! What comes out of them goes back to the thread of the window as something to do there.

use crate::pdf::{self, Pdf};
use crate::sheet::Leaf;
use crate::view::Piece;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use velora_core::gfx::{Gfx, Pixels};
use velora_core::log;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// To the window, with something to do in `lParam`: give it to [`receive`].
pub const MSG_DONE: u32 = WM_APP + 0x50;

type Done<W> = Box<dyn FnOnce(&W) + Send>;

/// Which piece of which page, of what size, and how many times the page had changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub leaf: Leaf,
    pub turn: u8,
    /// What the whole page measures, in pixels.
    pub whole: (u32, u32),
    pub piece: Piece,
    pub version: u32,
    /// For the bar at the side.
    pub small: bool,
}

/// A piece to draw. The first ones of a list are done first.
#[derive(Clone, Copy, Debug)]
pub struct Want {
    pub key: Key,
    pub from: (u32, u32),
    pub part: (u32, u32),
}

/// The open documents, for whoever works on the thread of PDFs.
#[derive(Default)]
pub struct Books {
    pub open: HashMap<u32, Pdf>,
    gfx: Option<Gfx>,
}

impl Books {
    /// Its own way of drawing, which takes a while to start and is seldom needed.
    pub fn gfx(&mut self) -> Result<&Gfx, String> {
        if self.gfx.is_none() {
            self.gfx = Some(Gfx::new().map_err(|e| e.to_string())?);
        }
        Ok(self.gfx.as_ref().expect("it was just made"))
    }

    /// Both at once, which the compiler would not allow one after the other.
    pub fn parts(&mut self) -> Result<(&HashMap<u32, Pdf>, &Gfx), String> {
        self.gfx()?;
        Ok((&self.open, self.gfx.as_ref().expect("it was just made")))
    }
}

type Job = Box<dyn FnOnce(&mut Books) + Send>;

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    wants: Vec<Want>,
    /// What is being drawn, and whether it has been left half way before.
    now: Option<(Want, bool)>,
    /// Nobody waits for that any more.
    unwanted: bool,
    over: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    bell: Condvar,
    /// Whether what is being drawn has to be left.
    hurry: AtomicBool,
}

type Aside = Box<dyn FnOnce() + Send>;
/// What is left to do, and whether it is over.
type Line = (Mutex<(VecDeque<Aside>, bool)>, Condvar);

/// What a window that shows pages has to know how to do.
pub trait Shows: 'static {
    fn drawn(&self, key: Key, pixels: Pixels);
    /// A form looks different, or something was written in it.
    fn form_changed(&self, written: bool);
}

pub struct Engine<W> {
    window: isize,
    pdf: Arc<Shared>,
    aside: Arc<Line>,
    _of: std::marker::PhantomData<fn(&W)>,
}

fn post<W>(window: isize, done: Done<W>) {
    let raw = Box::into_raw(Box::new(done));
    let sent = unsafe { PostMessageW(Some(HWND(window as *mut _)), MSG_DONE, WPARAM(0), LPARAM(raw as isize)) };
    if sent.is_err() {
        // The window is gone.
        drop(unsafe { Box::from_raw(raw) });
    }
}

/// Does what came with a [`MSG_DONE`].
///
/// # Safety
/// `l` must be that of the message, and the window the one the engine was made for.
pub unsafe fn receive<W>(window: &W, l: LPARAM) {
    let done = unsafe { Box::from_raw(l.0 as *mut Done<W>) };
    done(window);
}

impl<W: Shows> Engine<W> {
    pub fn new(window: HWND) -> Self {
        let engine = Self { window: window.0 as isize, pdf: Arc::default(), aside: Arc::default(), _of: std::marker::PhantomData };
        let (shared, window) = (engine.pdf.clone(), engine.window);
        std::thread::spawn(move || work::<W>(&shared, window));
        for _ in 0..2 {
            let line = engine.aside.clone();
            std::thread::spawn(move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                loop {
                    let job = {
                        let mut q = line.0.lock().unwrap();
                        loop {
                            if q.1 {
                                return;
                            }
                            match q.0.pop_front() {
                                Some(job) => break job,
                                None => q = line.1.wait(q).unwrap(),
                            }
                        }
                    };
                    job();
                }
            });
        }
        engine
    }

    /// Works with the documents, and then goes on with the result in the window.
    pub fn run<R: Send + 'static>(&self, job: impl FnOnce(&mut Books) -> R + Send + 'static, then: impl FnOnce(&W, R) + Send + 'static) {
        let window = self.window;
        let mut q = self.pdf.queue.lock().unwrap();
        q.jobs.push_back(Box::new(move |books| {
            let result = job(books);
            post::<W>(window, Box::new(move |w| then(w, result)));
        }));
        // A page that takes long is left once, but not for ever.
        if q.now.as_ref().is_some_and(|(_, again)| !again) {
            self.pdf.hurry.store(true, Relaxed);
        }
        self.pdf.bell.notify_one();
    }

    /// The same without the documents, while others work. `soon` goes before the rest.
    pub fn aside<R: Send + 'static>(&self, soon: bool, job: impl FnOnce() -> R + Send + 'static, then: impl FnOnce(&W, R) + Send + 'static) {
        let window = self.window;
        let job: Aside = Box::new(move || {
            let result = job();
            post::<W>(window, Box::new(move |w| then(w, result)));
        });
        let mut q = self.aside.0.lock().unwrap();
        if soon { q.0.push_front(job) } else { q.0.push_back(job) }
        self.aside.1.notify_one();
    }

    /// What has to be drawn from now on, instead of what was asked before.
    pub fn want(&self, mut list: Vec<Want>) {
        let mut q = self.pdf.queue.lock().unwrap();
        if let Some((now, _)) = &q.now {
            let (before, now) = (list.len(), now.key);
            list.retain(|w| w.key != now);
            q.unwanted = list.len() == before;
            if q.unwanted {
                self.pdf.hurry.store(true, Relaxed);
            }
        }
        q.wants = list;
        self.pdf.bell.notify_one();
    }
}

impl<W> Drop for Engine<W> {
    fn drop(&mut self) {
        self.pdf.queue.lock().unwrap().over = true;
        self.pdf.hurry.store(true, Relaxed);
        self.pdf.bell.notify_all();
        self.aside.0.lock().unwrap().1 = true;
        self.aside.1.notify_all();
    }
}

enum Next {
    Job(Job),
    Draw(Want),
    /// Only the time of the forms has passed.
    Tick,
}

fn work<W: Shows>(shared: &Shared, window: isize) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut books = Books::default();
    loop {
        let wait = pdf::tick();
        let (looks, written) = pdf::form_news();
        if looks || written {
            post::<W>(window, Box::new(move |w| w.form_changed(written)));
        }
        let next = {
            let mut q = shared.queue.lock().unwrap();
            loop {
                if q.over {
                    return;
                }
                shared.hurry.store(false, Relaxed);
                if let Some(job) = q.jobs.pop_front() {
                    break Next::Job(job);
                }
                let unwanted = std::mem::take(&mut q.unwanted);
                if let Some((want, _)) = q.now.take().filter(|_| !unwanted) {
                    // It was left half way.
                    q.now = Some((want, true));
                    break Next::Draw(want);
                }
                if !q.wants.is_empty() {
                    let want = q.wants.remove(0);
                    q.now = Some((want, false));
                    break Next::Draw(want);
                }
                match wait {
                    Some(time) => {
                        let (again, over) = shared.bell.wait_timeout(q, time).unwrap();
                        q = again;
                        if over.timed_out() {
                            break Next::Tick;
                        }
                    }
                    None => q = shared.bell.wait(q).unwrap(),
                }
            }
        };
        match next {
            Next::Tick => {}
            Next::Job(job) => job(&mut books),
            Next::Draw(want) => {
                let k = want.key;
                let stop = || shared.hurry.load(Relaxed);
                let (whole, from) = ((k.whole.0 as i32, k.whole.1 as i32), (want.from.0 as i32, want.from.1 as i32));
                let started = std::time::Instant::now();
                let pixels = books.open.get(&k.leaf.source).and_then(|b| b.draw(k.leaf.index as usize, k.turn, whole, from, want.part, !k.small, &stop));
                let mut q = shared.queue.lock().unwrap();
                if pixels.is_some() || !shared.hurry.load(Relaxed) {
                    // Done, or impossible.
                    q.now = None;
                }
                drop(q);
                if let Some(pixels) = pixels {
                    if cfg!(debug_assertions) && started.elapsed().as_millis() > 250 {
                        log!("page {} took {} ms", k.leaf.index + 1, started.elapsed().as_millis());
                    }
                    post::<W>(window, Box::new(move |w| w.drawn(k, pixels)));
                }
            }
        }
    }
}
