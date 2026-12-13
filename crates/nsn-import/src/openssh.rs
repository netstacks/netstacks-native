//! An OpenSSH client configuration (`~/.ssh/config`).
//!
//! Each `Host` alias without a wildcard becomes an SSH session with its
//! `HostName` and `Port`. `ProxyJump` becomes a chain of jump sessions. `User`,
//! `IdentityFile` and `ProxyCommand` are warnings, because a saved session's
//! login comes from its credential profile. `Match` blocks are skipped.

use std::collections::HashMap;

use crate::model::{ImportSession, Preview, Target};

/// How deep `Include` goes before it is cut off (OpenSSH's own limit is 16).
const MAX_INCLUDE_DEPTH: usize = 8;

/// One `Host` line and the settings under it, the first value of each winning.
struct Block {
    aliases: Vec<String>,
    settings: HashMap<String, String>,
}

/// One hop of a `ProxyJump`.
struct Hop {
    user: Option<String>,
    host: String,
    port: Option<u16>,
}

/// Parse `text`. `include` is given each `Include` pattern as written and
/// returns the text of every file it names; the caller resolves a relative
/// pattern against `~/.ssh` and expands wildcards.
pub fn parse_ssh_config(text: &str, include: &mut dyn FnMut(&str) -> Vec<String>) -> Preview {
    let mut preview = Preview::default();
    let mut lines = Vec::new();
    expand(text, include, 0, &mut lines, &mut preview);
    let blocks = blocks(&lines, &mut preview);
    let mut aliases: HashMap<String, usize> = HashMap::new();
    let mut pending: Vec<(usize, String)> = Vec::new();
    let mut wildcards = 0;
    for block in &blocks {
        for alias in &block.aliases {
            if alias.contains(['*', '?', '!']) {
                wildcards += 1;
                continue;
            }
            if aliases.contains_key(alias) {
                continue;
            }
            aliases.insert(alias.clone(), preview.sessions.len());
            if let Some(jump) = block.settings.get("proxyjump")
                && !jump.eq_ignore_ascii_case("none")
            {
                pending.push((preview.sessions.len(), jump.clone()));
            }
            let session = session(alias, &block.settings);
            preview.sessions.push(session);
        }
    }
    if wildcards > 0 {
        preview.warnings.push(format!(
            "{wildcards} Host pattern{} with wildcards {} skipped: they are defaults, not hosts",
            if wildcards == 1 { "" } else { "s" },
            if wildcards == 1 { "was" } else { "were" },
        ));
    }
    for (target, jump) in pending {
        chain(target, &jump, &mut aliases, &mut preview);
    }
    preview
}

/// The lines of `text`, with each `Include` replaced by the lines it names.
fn expand(
    text: &str,
    include: &mut dyn FnMut(&str) -> Vec<String>,
    depth: usize,
    out: &mut Vec<String>,
    preview: &mut Preview,
) {
    for line in text.lines() {
        let (keyword, values) = split_line(line);
        if keyword.eq_ignore_ascii_case("include") {
            if depth >= MAX_INCLUDE_DEPTH {
                preview
                    .warnings
                    .push("An Include nested too deeply was skipped".to_owned());
                continue;
            }
            for pattern in values {
                let files = include(&pattern);
                if files.is_empty() {
                    preview
                        .warnings
                        .push(format!("Include \"{pattern}\" matched no readable file"));
                }
                for file in files {
                    expand(&file, include, depth + 1, out, preview);
                }
            }
        } else {
            out.push(line.to_owned());
        }
    }
}

/// The keyword of a line and its values, with quotes and comments undone. A
/// blank or comment line has an empty keyword.
fn split_line(line: &str) -> (String, Vec<String>) {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quoted = false;
    for character in line.trim().chars() {
        match character {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '#' if !quoted && !started => break,
            character if !quoted && character.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            '=' if !quoted && words.len() <= 1 && !(words.len() == 1 && started) => {
                // `=` between the keyword and its first value.
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            other => {
                current.push(other);
                started = true;
            }
        }
    }
    if started {
        words.push(current);
    }
    if words.is_empty() {
        return (String::new(), Vec::new());
    }
    let keyword = words.remove(0);
    (keyword, words)
}

fn blocks(lines: &[String], preview: &mut Preview) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    // `None` before the first Host line, and inside a Match block.
    let mut open = false;
    for line in lines {
        let (keyword, values) = split_line(line);
        match keyword.to_lowercase().as_str() {
            "" => {}
            "host" => {
                blocks.push(Block {
                    aliases: values,
                    settings: HashMap::new(),
                });
                open = true;
            }
            "match" => {
                preview.warnings.push(format!(
                    "The Match block \"{}\" was skipped",
                    values.join(" ")
                ));
                open = false;
            }
            other => {
                if open && let Some(block) = blocks.last_mut() {
                    block
                        .settings
                        .entry(other.to_owned())
                        .or_insert_with(|| values.join(" "));
                }
            }
        }
    }
    blocks
}

fn session(alias: &str, settings: &HashMap<String, String>) -> ImportSession {
    let mut warnings = Vec::new();
    let host = settings
        .get("hostname")
        .map(|host| host.replace("%h", alias))
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| alias.to_owned());
    let port = match settings.get("port") {
        None => 22,
        Some(text) => text
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .unwrap_or_else(|| {
                warnings.push(format!(
                    "the port \"{text}\" is not 1 to 65535, so 22 was used"
                ));
                22
            }),
    };
    for (key, what) in [("user", "login"), ("identityfile", "key file")] {
        if let Some(value) = settings.get(key) {
            warnings.push(format!(
                "its {what} \"{value}\" was not imported: the login comes from the credential profile"
            ));
        }
    }
    if let Some(command) = settings.get("proxycommand") {
        warnings.push(format!("its ProxyCommand \"{command}\" was not imported"));
    }
    ImportSession {
        name: alias.to_owned(),
        folder: Vec::new(),
        target: Target::Ssh { host, port },
        jump: None,
        warnings,
    }
}

fn hop(text: &str) -> Hop {
    let text = text
        .strip_prefix("ssh://")
        .unwrap_or(text)
        .trim_end_matches('/');
    let (user, rest) = match text.rsplit_once('@') {
        Some((user, rest)) => (Some(user.to_owned()), rest),
        None => (None, text),
    };
    // `[v6]:22`, `host:22` and a bare `host` or `::1`.
    let (host, port) = if let Some(inner) = rest.strip_prefix('[')
        && let Some((host, after)) = inner.split_once(']')
    {
        (
            host,
            after.strip_prefix(':').and_then(|port| port.parse().ok()),
        )
    } else if rest.matches(':').count() == 1
        && let Some((host, port)) = rest.split_once(':')
    {
        (host, port.parse().ok())
    } else {
        (rest, None)
    };
    Hop {
        user,
        host: host.to_owned(),
        port,
    }
}

/// Make the hops of `jump` jump sessions and chain them to `target`.
fn chain(target: usize, jump: &str, aliases: &mut HashMap<String, usize>, preview: &mut Preview) {
    let mut previous: Option<usize> = None;
    let hops: Vec<usize> = jump
        .split(',')
        .map(str::trim)
        .filter(|hop| !hop.is_empty())
        .map(|text| {
            let hop = hop(text);
            let at = hop_session(
                &hop,
                &preview.sessions[target].name.clone(),
                aliases,
                preview,
            );
            if let Some(before) = previous
                && preview.sessions[at].jump.is_none()
                && before != at
            {
                preview.sessions[at].jump = Some(before);
            }
            previous = Some(at);
            at
        })
        .collect();
    if let Some(last) = hops.last().copied()
        && last != target
    {
        preview.sessions[target].jump = Some(last);
    }
}

/// The session for `hop`: the alias it names, or one made for it.
fn hop_session(
    hop: &Hop,
    reached: &str,
    aliases: &mut HashMap<String, usize>,
    preview: &mut Preview,
) -> usize {
    if hop.port.is_none()
        && let Some(&at) = aliases.get(&hop.host)
    {
        return at;
    }
    let port = hop.port.unwrap_or(22);
    let name = if port == 22 {
        hop.host.clone()
    } else {
        format!("{}:{port}", hop.host)
    };
    if let Some(&at) = aliases.get(&name) {
        return at;
    }
    let mut warnings = vec![format!("made as the jump session of {reached}")];
    if let Some(user) = &hop.user {
        warnings.push(format!(
            "its login \"{user}\" was not imported: the login comes from the credential profile"
        ));
    }
    aliases.insert(name.clone(), preview.sessions.len());
    preview.sessions.push(ImportSession {
        name,
        folder: Vec::new(),
        target: Target::Ssh {
            host: hop.host.clone(),
            port,
        },
        jump: None,
        warnings,
    });
    preview.sessions.len() - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_includes(_: &str) -> Vec<String> {
        Vec::new()
    }

    #[test]
    fn hosts_ports_and_comments_are_read() {
        let preview = parse_ssh_config(
            "# my hosts\nHost web\n  HostName 10.0.0.5 # the web box\n  Port 2200\n  User deploy\n  IdentityFile ~/.ssh/id_ed25519\n\nHost db\nHostName=db.example.com\n",
            &mut no_includes,
        );
        let described = preview
            .sessions
            .iter()
            .map(|session| (session.name.as_str(), session.target.describe()))
            .collect::<Vec<_>>();
        assert_eq!(
            described,
            vec![
                ("web", "ssh 10.0.0.5:2200".to_owned()),
                ("db", "ssh db.example.com:22".to_owned()),
            ]
        );
        assert_eq!(preview.sessions[0].warnings.len(), 2);
        assert!(preview.sessions[0].warnings[0].contains("deploy"));
        assert_eq!(preview.sessions[1].warnings, Vec::<String>::new());
    }

    #[test]
    fn wildcard_hosts_and_match_blocks_are_skipped_with_a_warning() {
        let preview = parse_ssh_config(
            "Host *\n  ServerAliveInterval 30\nHost *.lab !bad.lab\n  User x\nMatch host web exec \"true\"\n  Port 99\nHost real\n  HostName r\n",
            &mut no_includes,
        );
        assert_eq!(preview.sessions.len(), 1);
        assert_eq!(preview.sessions[0].target.describe(), "ssh r:22");
        assert_eq!(preview.warnings.len(), 2);
        assert!(preview.warnings[0].contains("Match block"));
        assert!(preview.warnings[1].contains("wildcards"));
    }

    #[test]
    fn a_host_line_with_several_aliases_makes_each_a_session() {
        let preview = parse_ssh_config("Host a b\n  HostName shared\n  Port 2\n", &mut no_includes);
        assert_eq!(preview.sessions.len(), 2);
        assert!(
            preview
                .sessions
                .iter()
                .all(|session| session.target.describe() == "ssh shared:2")
        );
    }

    #[test]
    fn include_is_followed_and_a_missing_file_is_a_warning() {
        let mut seen = Vec::new();
        let mut include = |pattern: &str| {
            seen.push(pattern.to_owned());
            if pattern == "conf.d/*" {
                vec!["Host inc\n  HostName included\n".to_owned()]
            } else {
                Vec::new()
            }
        };
        let preview = parse_ssh_config(
            "Include conf.d/*\nInclude gone\nHost top\n  HostName t\n",
            &mut include,
        );
        assert_eq!(seen, vec!["conf.d/*", "gone"]);
        let names = preview
            .sessions
            .iter()
            .map(|session| session.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["inc", "top"]);
        assert_eq!(preview.warnings.len(), 1);
        assert!(preview.warnings[0].contains("gone"));
    }

    #[test]
    fn an_include_that_includes_itself_stops() {
        let mut include = |_: &str| vec!["Include loop\nHost x\n".to_owned()];
        let preview = parse_ssh_config("Include loop\n", &mut include);
        assert!(preview.warnings.iter().any(|w| w.contains("too deeply")));
    }

    #[test]
    fn a_two_hop_proxy_jump_makes_a_chain_of_jump_sessions() {
        let preview = parse_ssh_config(
            "Host target\n  HostName 10.9.9.9\n  ProxyJump ops@bastion1,bastion2:2222\n\nHost bastion1\n  HostName 192.0.2.1\n",
            &mut no_includes,
        );
        let names = preview
            .sessions
            .iter()
            .map(|session| session.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["target", "bastion1", "bastion2:2222"]);
        // target -> bastion2:2222 -> bastion1
        assert_eq!(preview.sessions[0].jump, Some(2));
        assert_eq!(preview.sessions[2].jump, Some(1));
        assert_eq!(preview.sessions[1].jump, None);
        assert_eq!(preview.sessions[2].target.describe(), "ssh bastion2:2222");
        let rows = preview.rows(&[0]);
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            vec!["bastion1", "bastion2:2222", "target"]
        );
        assert_eq!(rows[2].jump.as_deref(), Some("bastion2:2222"));
    }

    #[test]
    fn a_hop_that_is_not_a_host_block_is_made_once_and_warned_about() {
        let preview = parse_ssh_config(
            "Host a\n  ProxyJump ops@gw.example.com\nHost b\n  ProxyJump gw.example.com\nHost c\n  ProxyJump none\n",
            &mut no_includes,
        );
        assert_eq!(preview.sessions.len(), 4);
        let gateway = &preview.sessions[3];
        assert_eq!(gateway.name, "gw.example.com");
        assert!(gateway.warnings.iter().any(|w| w.contains("ops")));
        assert_eq!(preview.sessions[0].jump, Some(3));
        assert_eq!(preview.sessions[1].jump, Some(3));
        assert_eq!(preview.sessions[2].jump, None);
    }

    #[test]
    fn a_port_out_of_range_falls_back_with_a_warning() {
        let preview = parse_ssh_config("Host a\n  Port 70000\n", &mut no_includes);
        assert_eq!(preview.sessions[0].target.describe(), "ssh a:22");
        assert_eq!(preview.sessions[0].warnings.len(), 1);
    }

    #[test]
    fn quoted_values_keep_their_spaces() {
        let (keyword, values) = split_line("IdentityFile \"/home/a b/key\"  # note");
        assert_eq!(keyword, "IdentityFile");
        assert_eq!(values, vec!["/home/a b/key"]);
        assert_eq!(split_line("   # only a comment").0, "");
    }
}
