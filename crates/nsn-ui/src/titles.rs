//! What a tab and the header call a session (`docs/06` §10, M1-T8c).
//!
//! A tab shows the saved session's name, or the host for Quick connect. A local
//! shell shows "Local shell" and the folder it is in: from the shell's OSC 7
//! report, or else from the title it sets, with a leading `user@host:` taken
//! off. Two tabs never read the same: [`distinct`] adds a number to later ones.

/// The name of every local shell.
pub(crate) const LOCAL_SHELL: &str = "Local shell";

/// The path of an OSC 7 `file://host/path` report, percent-decoded.
pub(crate) fn path_from_osc7(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file://")?;
    // The host ends at the first slash; the path starts there.
    let path = &rest[rest.find('/')?..];
    let decoded = percent_decode(path)?;
    (!decoded.is_empty()).then_some(decoded)
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = text.get(index + 1..index + 3)?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

/// What a local shell's title says about where it is: the title with a leading
/// `user@host:` taken off, as zsh, Oh My Zsh and bash prompts set it. `None`
/// for a blank title.
pub(crate) fn place_from_title(title: &str) -> Option<String> {
    let title = title.trim();
    let place = match title.split_once(':') {
        Some((prefix, rest)) if is_user_at_host(prefix) => rest.trim(),
        _ => title,
    };
    (!place.is_empty()).then(|| place.to_owned())
}

fn is_user_at_host(prefix: &str) -> bool {
    prefix.split_once('@').is_some_and(|(user, host)| {
        !user.is_empty()
            && !host.is_empty()
            && !prefix.contains(char::is_whitespace)
            && !prefix.contains('/')
    })
}

/// A path as a person reads it: the home folder as `~`.
pub(crate) fn display_path(path: &str, home: Option<&str>) -> String {
    let path = if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    };
    match home.map(|home| home.trim_end_matches('/')) {
        Some(home) if !home.is_empty() && path == home => "~".to_owned(),
        Some(home) if !home.is_empty() && path.starts_with(&format!("{home}/")) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}

/// The last folder of a place, for a tab: `~/src/netstacks` reads `netstacks`;
/// `~` and `/` stay as they are. A place that is not a path is kept whole.
pub(crate) fn short_place(place: &str) -> String {
    if !(place.starts_with('/') || place.starts_with('~')) || place == "/" || place == "~" {
        return place.to_owned();
    }
    place
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|last| !last.is_empty())
        .unwrap_or(place)
        .to_owned()
}

/// A local shell's tab title: "Local shell", then the folder when it is known.
pub(crate) fn local_title(place: Option<&str>) -> String {
    match place {
        Some(place) => format!("{LOCAL_SHELL} \u{b7} {}", short_place(place)),
        None => LOCAL_SHELL.to_owned(),
    }
}

/// `titles` with a number after every repeat, so no two read the same: the
/// second "core-rtr-01" becomes "core-rtr-01 (2)".
pub(crate) fn distinct(titles: &[String]) -> Vec<String> {
    let mut shown: Vec<String> = Vec::with_capacity(titles.len());
    for title in titles {
        let mut candidate = title.clone();
        let mut number = 1;
        while shown.contains(&candidate) || (number > 1 && titles.contains(&candidate)) {
            number += 1;
            candidate = format!("{title} ({number})");
        }
        shown.push(candidate);
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_osc7_report_gives_its_decoded_path() {
        assert_eq!(
            path_from_osc7("file://mac.local/Users/me/My%20Code").as_deref(),
            Some("/Users/me/My Code")
        );
        assert_eq!(path_from_osc7("file:///tmp").as_deref(), Some("/tmp"));
        assert_eq!(path_from_osc7("http://host/x"), None);
        assert_eq!(path_from_osc7("file://host"), None);
        assert_eq!(path_from_osc7("file://host/bad%zz"), None);
    }

    #[test]
    fn a_title_loses_its_user_at_host_prefix() {
        assert_eq!(
            place_from_title("cwdavis@DNWLHW5C:~/netstacks-native").as_deref(),
            Some("~/netstacks-native")
        );
        assert_eq!(
            place_from_title("cwdavis@devbot-01:~").as_deref(),
            Some("~")
        );
        // bash puts a space after the colon.
        assert_eq!(
            place_from_title("me@box: /var/log").as_deref(),
            Some("/var/log")
        );
        // A title with no prefix is kept, a colon in it included.
        assert_eq!(
            place_from_title("vim notes.txt").as_deref(),
            Some("vim notes.txt")
        );
        assert_eq!(
            place_from_title("make: build").as_deref(),
            Some("make: build")
        );
        assert_eq!(place_from_title("   "), None);
    }

    #[test]
    fn paths_read_with_home_as_a_tilde() {
        let home = Some("/Users/me");
        assert_eq!(display_path("/Users/me", home), "~");
        assert_eq!(display_path("/Users/me/src/", home), "~/src");
        assert_eq!(display_path("/Users/meadow", home), "/Users/meadow");
        assert_eq!(display_path("/", home), "/");
        assert_eq!(display_path("/tmp", None), "/tmp");
    }

    #[test]
    fn a_local_shell_shows_its_last_folder() {
        assert_eq!(local_title(None), "Local shell");
        assert_eq!(
            local_title(Some("~/src/netstacks-native")),
            "Local shell \u{b7} netstacks-native"
        );
        assert_eq!(local_title(Some("~")), "Local shell \u{b7} ~");
        assert_eq!(local_title(Some("/")), "Local shell \u{b7} /");
        assert_eq!(local_title(Some("htop")), "Local shell \u{b7} htop");
    }

    #[test]
    fn repeated_titles_get_a_number() {
        let titles = ["a", "b", "a", "a", "a (2)"].map(str::to_owned);
        assert_eq!(distinct(&titles), ["a", "b", "a (3)", "a (4)", "a (2)"]);
        let shells = ["Local shell", "Local shell"].map(str::to_owned);
        assert_eq!(distinct(&shells), ["Local shell", "Local shell (2)"]);
    }
}
