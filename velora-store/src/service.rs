//! What the store knows, through the command that comes with it. It works without Explorer, unlike its window, and says
//! everything in lines of JSON.

use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use velora_core::log;

/// An application or a game as it is seen in a list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Product {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub category: String,
    pub logo: String,
    /// As the store writes it, in the money of the country.
    pub price: String,
    pub free: bool,
    pub families: Vec<String>,
}

/// Everything about one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail {
    pub product: Product,
    pub description: String,
    pub notes: String,
    pub screenshots: Vec<String>,
    pub age: String,
    pub trial: bool,
    /// From 0 to 5, and from how many people. `None` when the store does not say.
    pub rating: Option<(f32, u64)>,
}

/// One that is on this computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Owned {
    /// The family of its package or, when it is not in one, its identifier in the store.
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
}

impl Owned {
    pub fn is(&self, product: &Product) -> bool {
        let same = |other: &str| other.eq_ignore_ascii_case(&self.id);
        same(&product.id) || product.families.iter().any(|f| same(f))
    }
}

/// Why the store did not do something.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// This Windows has no such command.
    Missing,
    /// It has it, but from before it knew how to answer in JSON.
    Old,
    /// It took too long.
    Late,
    Said(String),
}

#[derive(Debug, PartialEq)]
enum Line {
    Item(Value),
    Progress(f32),
    Error(String),
    /// The last one, with whether everything went well.
    End(bool),
    /// Something that does not matter here.
    Nothing,
    /// Not a line of JSON.
    Words,
}

/// Whether a text looks like the identifier of a product, such as `9NCBCSZSJRSB`.
pub fn is_product(text: &str) -> bool {
    let (length, begins) = (text.len(), text.to_ascii_uppercase());
    let shape = (length == 12 && begins.starts_with('9')) || (length == 14 && begins.starts_with("XP"));
    shape && text.chars().all(|c| c.is_ascii_alphanumeric()) && text.chars().any(|c| c.is_ascii_digit())
}

fn program() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\WindowsApps\store.exe");
    // It is a link that only Windows can follow, so it cannot be opened to see whether it is there.
    path.symlink_metadata().is_ok().then_some(path)
}

pub fn is_there() -> bool {
    program().is_some()
}

/// Looks for a number under a name, at any depth.
fn number(value: &Value, name: &str) -> Option<f64> {
    match value {
        Value::Object(map) => map.get(name).and_then(Value::as_f64).or_else(|| map.values().find_map(|v| number(v, name))),
        _ => None,
    }
}

fn read(line: &str) -> Line {
    let Ok(mut line) = serde_json::from_str::<Value>(line.trim().trim_start_matches('\u{FEFF}')) else { return Line::Words };
    let data = line["data"].take();
    match line["type"].as_str().unwrap_or_default() {
        "item" | "result" => Line::Item(data),
        "error" => Line::Error(data["message"].as_str().unwrap_or_default().to_owned()),
        "completed" => Line::End(data["status"] == "succeeded"),
        "metadata" => Line::Nothing,
        _ => number(&data, "percentComplete").map_or(Line::Nothing, |p| Line::Progress((p / 100.0).clamp(0.0, 1.0) as f32)),
    }
}

/// Ends a command that takes longer than it should.
fn watch(child: Arc<Mutex<Child>>, patience: Duration) -> (std::sync::mpsc::Sender<()>, Arc<Mutex<bool>>) {
    let (done, over) = channel::<()>();
    let late = Arc::new(Mutex::new(false));
    let told = late.clone();
    std::thread::spawn(move || {
        if over.recv_timeout(patience) == Err(RecvTimeoutError::Timeout) {
            *told.lock().unwrap() = true;
            let _ = child.lock().unwrap().kill();
        }
    });
    (done, late)
}

/// Runs a command. `heard` gets each thing as soon as it comes.
fn run(arguments: &[&str], patience: Option<Duration>, mut heard: impl FnMut(Line)) -> Result<(), Failure> {
    const NO_WINDOW: u32 = 0x0800_0000;
    let program = program().ok_or(Failure::Missing)?;
    let mut command = Command::new(program);
    command.args(arguments).args(["--format", "jsonl"]).creation_flags(NO_WINDOW);
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| {
        log!("store: {e}");
        Failure::Missing
    })?;
    let out = child.stdout.take();
    let child = Arc::new(Mutex::new(child));
    let guard = patience.map(|p| watch(child.clone(), p));
    let (mut trouble, mut well, mut spoke) = (String::new(), false, false);
    for line in out.into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok) {
        let line = read(&line);
        spoke |= line != Line::Words;
        match line {
            Line::Error(message) => trouble = message,
            Line::End(ok) => well = ok,
            Line::Nothing | Line::Words => {}
            other => heard(other),
        }
    }
    let late = guard.is_some_and(|(_, late)| *late.lock().unwrap());
    let _ = child.lock().unwrap().wait();
    if well {
        return Ok(());
    }
    log!("store {}: {trouble}", arguments.first().unwrap_or(&""));
    Err(match (late, spoke) {
        (true, _) => Failure::Late,
        // One that knows JSON uses it even to complain.
        (_, false) => Failure::Old,
        _ => Failure::Said(trouble),
    })
}

/// The percentage in a line such as `Downloading: 55%`.
fn percentage(line: &str) -> Option<f32> {
    let before = &line[..line.find('%')?];
    let digits = before.rsplit(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok().filter(|p| *p <= 100.0).map(|p: f32| p / 100.0)
}

/// Brings the Microsoft Store itself up to date, through its own command as it was before knowing JSON.
pub fn renew(mut heard: impl FnMut(f32)) -> Result<(), Failure> {
    const FAMILY: &str = "Microsoft.WindowsStore_8wekyb3d8bbwe";
    const NO_WINDOW: u32 = 0x0800_0000;
    /// Windows cannot change it while its command is running, and the command waits for the change: once it has been
    /// silent for this long it has to go. What it began goes on without it.
    const SILENCE: Duration = Duration::from_secs(15);
    let mut child = Command::new(program().ok_or(Failure::Missing)?)
        .args(["update", FAMILY, "--apply"])
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Failure::Missing)?;
    let (says, said) = channel::<String>();
    let out = child.stdout.take();
    std::thread::spawn(move || {
        for line in out.into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok) {
            let _ = says.send(line);
        }
    });
    while let Ok(line) = said.recv_timeout(SILENCE) {
        if let Some(at) = percentage(&line) {
            heard(at * 0.9);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    // Each try is a moment in which Windows cannot change it either.
    for i in 0..60 {
        std::thread::sleep(Duration::from_secs(5));
        if is_ready() {
            return Ok(());
        }
        heard((0.9 + i as f32 * 0.002).min(0.99));
    }
    Err(Failure::Late)
}

/// Whether the command answers as it has to.
fn is_ready() -> bool {
    run(&["app-categories"], Some(SHORT), |_| {}).is_ok()
}

const SHORT: Duration = Duration::from_secs(60);

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().trim().to_owned()
}

fn texts(value: &Value, name: &str) -> Vec<String> {
    value[name].as_array().into_iter().flatten().filter_map(|v| Some(v.as_str()?.to_owned())).collect()
}

fn product(value: &Value) -> Option<Product> {
    let id = text(value, "productId");
    let price = text(value, "displayPrice");
    // Those that are not in a package have no number, only a word.
    let free = value["price"].as_f64() == Some(0.0) || (value["price"].is_null() && matches!(price.as_str(), "Gratis" | "Free"));
    is_product(&id).then(|| Product {
        name: text(value, "name"),
        publisher: text(value, "publisherName"),
        category: texts(value, "categories").into_iter().next().unwrap_or_default(),
        logo: text(value, "logo"),
        families: texts(value, "packageFamilyNames"),
        id,
        price,
        free,
    })
}

fn detail(value: &Value) -> Option<Detail> {
    let (about, rating) = (&value["productDetails"], &value["ratingSummary"]);
    let (stars, people) = (rating["averageRating"].as_f64().unwrap_or(0.0), rating["reviewCount"].as_f64().unwrap_or(0.0));
    Some(Detail {
        product: product(about)?,
        description: text(about, "description").replace("\r\n", "\n"),
        notes: text(about, "notes").replace("\r\n", "\n"),
        screenshots: texts(about, "screenshots"),
        age: about["ratingAge"].as_f64().filter(|a| *a > 0.0).map(|a| format!("{a}+")).unwrap_or_default(),
        trial: about["hasTrial"] == true,
        rating: (stars > 0.0 && people > 0.0).then_some((stars as f32, people as u64)),
    })
}

fn owned(value: &Value) -> Option<Owned> {
    let id = text(value, "packageId");
    (!id.is_empty()).then(|| Owned { id, name: text(value, "displayName"), publisher: text(value, "publisher"), version: text(value, "version") })
}

fn language() -> &'static str {
    if velora_core::i18n::spanish() { "es" } else { "en" }
}

/// What someone writes must not be taken for an option.
fn plain(words: &str) -> String {
    words.trim().trim_start_matches(['-', '/']).trim().to_owned()
}

/// A list of products. `page` begins at 1, for the lists that have several.
pub fn list(arguments: &[String], page: Option<u32>, mut heard: impl FnMut(Product)) -> Result<(), Failure> {
    let page = page.map(|p| p.to_string());
    let mut all: Vec<&str> = arguments.iter().map(String::as_str).collect();
    all.extend(["--language", language()]);
    if let Some(page) = &page {
        all.extend(["--page", page]);
    }
    run(&all, Some(SHORT), |line| {
        if let Line::Item(value) = line
            && let Some(product) = product(&value)
        {
            heard(product);
        }
    })
}

/// The arguments of a search.
pub fn search(words: &str) -> Vec<String> {
    vec!["search".into(), plain(words)]
}

pub fn show(id: &str) -> Result<Detail, Failure> {
    let mut found = None;
    run(&["show", id, "--language", language()], Some(SHORT), |line| {
        if let Line::Item(value) = line {
            found = detail(&value);
        }
    })?;
    found.ok_or(Failure::Said(String::new()))
}

pub fn installed() -> Result<Vec<Owned>, Failure> {
    collect(&["installed", "--sort", "name"])
}

/// Those that have a newer version. It takes about ten seconds.
pub fn updates() -> Result<Vec<Owned>, Failure> {
    collect(&["updates"])
}

fn collect(arguments: &[&str]) -> Result<Vec<Owned>, Failure> {
    let mut all = Vec::new();
    run(arguments, Some(3 * SHORT), |line| {
        if let Line::Item(value) = line {
            all.extend(owned(&value));
        }
    })?;
    Ok(all)
}

/// Installs one. `heard` gets how much is done, from 0 to 1.
pub fn install(id: &str, heard: impl FnMut(f32)) -> Result<(), Failure> {
    carry_out(&["install", id], heard)
}

pub fn update(id: &str, heard: impl FnMut(f32)) -> Result<(), Failure> {
    carry_out(&["update", id, "--apply"], heard)
}

fn carry_out(arguments: &[&str], mut heard: impl FnMut(f32)) -> Result<(), Failure> {
    run(arguments, None, |line| {
        if let Line::Progress(at) = line {
            heard(at);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_told_from_words() {
        assert!(is_product("9NCBCSZSJRSB") && is_product("XPDC2RH70K22MN") && is_product("9wzdncrfj3tj"));
        for other in ["spotify", "9 lives game", "photoshop123", "", "XP", "--apply"] {
            assert!(!is_product(other), "{other}");
        }
    }

    #[test]
    fn lines_are_understood() {
        assert_eq!(read(r#"{"type":"completed","data":{"status":"succeeded"}}"#), Line::End(true));
        assert_eq!(read(r#"{"type":"completed","data":{"status":"failed"}}"#), Line::End(false));
        assert_eq!(read(r#"{"type":"error","data":{"code":"x","message":"No"}}"#), Line::Error("No".into()));
        assert_eq!(read(r#"{"type":"progress","data":{"state":{"percentComplete":42}}}"#), Line::Progress(0.42));
        assert_eq!(read("Unknown parameter(s): --format"), Line::Words);
        assert_eq!(read(r#"{"type":"metadata","data":{}}"#), Line::Nothing);
    }

    #[test]
    fn percentages_are_found_in_words() {
        assert_eq!(percentage("Downloading: 55%"), Some(0.55));
        assert_eq!(percentage("100%"), Some(1.0));
        for other in ["Checking updates…", "%", "Downloading: %", "900%"] {
            assert_eq!(percentage(other), None, "{other}");
        }
    }

    #[test]
    fn a_product_is_read_as_the_store_gives_it() {
        let read = |t: &str| product(&serde_json::from_str(t).unwrap());
        let packaged = read(r#"{"productId":"9NCBCSZSJRSB","name":"Spotify","publisherName":"Spotify AB","categories":["Música"],"logo":"https://a","displayPrice":"Gratis","price":0,"packageFamilyNames":["SpotifyAB.SpotifyMusic_zpdnekdrzrea0"]}"#).unwrap();
        assert!(packaged.free && packaged.category == "Música");
        let classic = read(r#"{"productId":"XPFD4T9N395QN6","name":"Photoshop","categories":[],"displayPrice":"De pago","price":null}"#).unwrap();
        assert!(!classic.free && classic.families.is_empty());
        assert_eq!(read(r#"{"productId":"","name":"Nothing"}"#), None);
        let here = |id: &str| Owned { id: id.into(), ..Default::default() };
        assert!(here("spotifyab.spotifymusic_zpdnekdrzrea0").is(&packaged) && here("XPFD4T9N395QN6").is(&classic) && !here("Other").is(&classic));
    }

    #[test]
    fn what_is_written_is_never_an_option() {
        assert_eq!(search("  --apply  "), ["search", "apply"]);
        assert_eq!(search("7-zip"), ["search", "7-zip"]);
    }

    /// Goes to the Internet.
    #[test]
    #[ignore]
    fn the_store_answers() {
        let mut all = Vec::new();
        list(&["browse-apps".into(), "top-free".into()], Some(1), |p| all.push(p)).unwrap();
        assert!(all.len() > 10 && all.iter().any(|p| p.free));
        let detail = show("9NCBCSZSJRSB").unwrap();
        assert!(detail.product.name.contains("Spotify") && !detail.screenshots.is_empty() && !detail.description.is_empty());
        assert!(matches!(show("9ZZZZZZZZZZZ"), Err(Failure::Said(m)) if !m.is_empty()));
    }
}
