//! Velora Store: find, install and update the applications of the Microsoft Store, without its own window, which only
//! works with Explorer.

#![windows_subsystem = "windows"]

mod owned;
mod pages;
mod pictures;
mod service;
mod window;
mod words;

use pages::Page;

/// `[updates | <identifier of a product> | <words to look for>]`
fn asked(arguments: &[String]) -> Option<Page> {
    let text = arguments.join(" ").trim().to_owned();
    match text.as_str() {
        "" => None,
        "updates" => Some(Page::Updates),
        id if service::is_product(id) => Some(Page::Product(id.to_uppercase())),
        words => Some(Page::Search(words.to_owned())),
    }
}

fn main() {
    velora_core::log::init("store");
    velora_core::shortcuts::serve("store");
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    window::run(asked(&arguments));
    velora_core::win::end();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_for_is_understood() {
        let page = |t: &str| asked(&t.split(' ').map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(page(""), None);
        assert_eq!(page("updates"), Some(Page::Updates));
        assert_eq!(page("9ncbcszsjrsb"), Some(Page::Product("9NCBCSZSJRSB".into())));
        assert_eq!(page("photo editor"), Some(Page::Search("photo editor".into())));
    }
}
