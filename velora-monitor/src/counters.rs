//! The performance counters of Windows, which is where the use of the graphics card is, program by program.

use windows::Win32::System::Performance::*;
use windows::core::HSTRING;

pub struct Counters {
    query: PDH_HQUERY,
    ready: bool,
}

#[derive(Clone, Copy)]
pub struct Counter(PDH_HCOUNTER);

// SAFETY: used by one thread at a time.
unsafe impl Send for Counters {}

const OK: u32 = 0;
const MORE_DATA: u32 = 0x8000_07D2;

impl Counters {
    pub fn new() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        (unsafe { PdhOpenQueryW(None, 0, &mut query) } == OK).then_some(Self { query, ready: false })
    }

    /// `path` is in English, whatever the language of Windows.
    pub fn add(&self, path: &str) -> Option<Counter> {
        let mut counter = PDH_HCOUNTER::default();
        (unsafe { PdhAddEnglishCounterW(self.query, &HSTRING::from(path), 0, &mut counter) } == OK).then_some(Counter(counter))
    }

    /// Looks at all of them. The first time there is nothing to compare with.
    pub fn collect(&mut self) -> bool {
        let done = unsafe { PdhCollectQueryData(self.query) } == OK;
        std::mem::replace(&mut self.ready, done) && done
    }

    /// The value of each instance.
    pub fn read(&self, counter: Counter) -> Vec<(String, f64)> {
        // Several cores together may go past a hundred.
        const NOT_CUT: u32 = 0x8000;
        let format = PDH_FMT(PDH_FMT_DOUBLE.0 | NOT_CUT);
        unsafe {
            let (mut size, mut count) = (0, 0);
            if PdhGetFormattedCounterArrayW(counter.0, format, &mut size, &mut count, None) != MORE_DATA {
                return Vec::new();
            }
            let mut room = vec![0u64; size as usize / 8 + 1];
            let items = room.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(counter.0, format, &mut size, &mut count, Some(items)) != OK {
                return Vec::new();
            }
            let valid = |i: &&PDH_FMT_COUNTERVALUE_ITEM_W| i.FmtValue.CStatus <= 1;
            let all = std::slice::from_raw_parts(items, count as usize);
            all.iter().filter(valid).map(|i| (i.szName.to_string().unwrap_or_default(), i.FmtValue.Anonymous.doubleValue)).collect()
        }
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}
