//! Well-known colours for the terminal, each published by its author for everybody to use.

use crate::theme::color::{Paint, parse_paint};
use crate::theme::{Color, TerminalStyle};

/// Background, text, cursor, selection, and the sixteen colours of programs.
#[rustfmt::skip]
const SCHEMES: &[(&str, [&str; 20])] = &[
    ("ubuntu", ["#300A24", "#FFFFFF", "#FFFFFF", "#B5D5FF55", "#2E3436", "#CC0000", "#4E9A06", "#C4A000", "#3465A4", "#75507B", "#06989A", "#D3D7CF", "#555753", "#EF2929", "#8AE234", "#FCE94F", "#729FCF", "#AD7FA8", "#34E2E2", "#EEEEEC"]),
    ("one-dark", ["#282C34", "#ABB2BF", "#528BFF", "#3E4451", "#282C34", "#E06C75", "#98C379", "#E5C07B", "#61AFEF", "#C678DD", "#56B6C2", "#ABB2BF", "#5C6370", "#E06C75", "#98C379", "#E5C07B", "#61AFEF", "#C678DD", "#56B6C2", "#FFFFFF"]),
    ("dracula", ["#282A36", "#F8F8F2", "#F8F8F2", "#44475A", "#21222C", "#FF5555", "#50FA7B", "#F1FA8C", "#BD93F9", "#FF79C6", "#8BE9FD", "#F8F8F2", "#6272A4", "#FF6E6E", "#69FF94", "#FFFFA5", "#D6ACFF", "#FF92DF", "#A4FFFF", "#FFFFFF"]),
    ("nord", ["#2E3440", "#D8DEE9", "#D8DEE9", "#434C5E", "#3B4252", "#BF616A", "#A3BE8C", "#EBCB8B", "#81A1C1", "#B48EAD", "#88C0D0", "#E5E9F0", "#4C566A", "#BF616A", "#A3BE8C", "#EBCB8B", "#81A1C1", "#B48EAD", "#8FBCBB", "#ECEFF4"]),
    ("tokyo-night", ["#1A1B26", "#C0CAF5", "#C0CAF5", "#33467C", "#15161E", "#F7768E", "#9ECE6A", "#E0AF68", "#7AA2F7", "#BB9AF7", "#7DCFFF", "#A9B1D6", "#414868", "#F7768E", "#9ECE6A", "#E0AF68", "#7AA2F7", "#BB9AF7", "#7DCFFF", "#C0CAF5"]),
    ("catppuccin", ["#1E1E2E", "#CDD6F4", "#F5E0DC", "#585B7088", "#45475A", "#F38BA8", "#A6E3A1", "#F9E2AF", "#89B4FA", "#F5C2E7", "#94E2D5", "#BAC2DE", "#585B70", "#F38BA8", "#A6E3A1", "#F9E2AF", "#89B4FA", "#F5C2E7", "#94E2D5", "#A6ADC8"]),
    ("gruvbox", ["#282828", "#EBDBB2", "#EBDBB2", "#504945", "#282828", "#CC241D", "#98971A", "#D79921", "#458588", "#B16286", "#689D6A", "#A89984", "#928374", "#FB4934", "#B8BB26", "#FABD2F", "#83A598", "#D3869B", "#8EC07C", "#EBDBB2"]),
    ("monokai", ["#272822", "#F8F8F2", "#F8F8F0", "#49483E", "#272822", "#F92672", "#A6E22E", "#F4BF75", "#66D9EF", "#AE81FF", "#A1EFE4", "#F8F8F2", "#75715E", "#F92672", "#A6E22E", "#F4BF75", "#66D9EF", "#AE81FF", "#A1EFE4", "#F9F8F5"]),
    ("github-dark", ["#0D1117", "#E6EDF3", "#2F81F7", "#264F78", "#484F58", "#FF7B72", "#3FB950", "#D29922", "#58A6FF", "#BC8CFF", "#39C5CF", "#B1BAC4", "#6E7681", "#FFA198", "#56D364", "#E3B341", "#79C0FF", "#D2A8FF", "#56D4DD", "#FFFFFF"]),
    ("solarized-dark", ["#002B36", "#839496", "#93A1A1", "#073642", "#073642", "#DC322F", "#859900", "#B58900", "#268BD2", "#D33682", "#2AA198", "#EEE8D5", "#586E75", "#CB4B16", "#859900", "#B58900", "#839496", "#6C71C4", "#93A1A1", "#FDF6E3"]),
    ("solarized-light", ["#FDF6E3", "#657B83", "#586E75", "#EEE8D5", "#073642", "#DC322F", "#859900", "#B58900", "#268BD2", "#D33682", "#2AA198", "#93A1A1", "#586E75", "#CB4B16", "#859900", "#B58900", "#657B83", "#6C71C4", "#93A1A1", "#657B83"]),
    ("github-light", ["#FFFFFF", "#1F2328", "#0969DA", "#0969DA33", "#24292F", "#CF222E", "#116329", "#4D2D00", "#0969DA", "#8250DF", "#1B7C83", "#6E7781", "#57606A", "#A40E26", "#1A7F37", "#633C01", "#218BFF", "#A475F9", "#3192AA", "#8C959F"]),
];

/// The identifiers of all of them.
pub fn all() -> impl Iterator<Item = &'static str> {
    SCHEMES.iter().map(|(id, _)| *id)
}

pub fn find(id: &str) -> Option<TerminalStyle> {
    let (_, texts) = SCHEMES.iter().find(|(known, _)| *known == id)?;
    let colors: Vec<Color> = texts.iter().filter_map(|t| match parse_paint(t) {
        Some(Paint::Fixed(color)) => Some(color),
        _ => None,
    }).collect();
    let [
        background, text, cursor, selection, black, red, green, yellow, blue, purple, cyan, white,
        bright_black, bright_red, bright_green, bright_yellow, bright_blue, bright_purple, bright_cyan, bright_white,
    ] = colors.try_into().ok()?;
    Some(TerminalStyle {
        background, text, cursor, selection, black, red, green, yellow, blue, purple, cyan, white,
        bright_black, bright_red, bright_green, bright_yellow, bright_blue, bright_purple, bright_cyan, bright_white,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::schema::{self, Kind};

    #[test]
    fn every_scheme_can_be_chosen_and_read() {
        let item = schema::find(schema::CONFIG, "terminal.scheme").unwrap();
        let Kind::Choice(options) = item.kind else { panic!("not a choice") };
        let offered: Vec<&str> = options.iter().map(|(id, _)| *id).filter(|id| *id != "theme").collect();
        assert_eq!(offered, all().collect::<Vec<_>>());
        assert!(all().all(|id| find(id).is_some()));
    }
}
