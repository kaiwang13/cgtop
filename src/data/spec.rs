//! Host specifications: `[name=]target [extra ssh args…]`.
//!
//! `target` is anything ssh accepts — `10.0.0.7`, `alice@gpu-a:2222`,
//! `[fe80::1]:22`, an alias from `~/.ssh/config` — or `local` for this machine.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSpec {
    /// Label shown in the UI.
    pub name: String,
    /// What ssh connects to (hostname, IP or ssh-config alias).
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub ssh_args: Vec<String>,
    /// Monitor this machine directly, without ssh.
    pub local: bool,
    /// The user gave an explicit `name = …`.
    pub explicit: bool,
    /// Address to display (ssh aliases are resolved with `ssh -G`).
    pub addr: String,
}

const LOCAL_NAMES: [&str; 4] = ["local", "localhost", "127.0.0.1", "::1"];

impl HostSpec {
    pub fn local(name: Option<String>) -> Self {
        let explicit = name.is_some();
        let name = name.unwrap_or_else(local_hostname);
        HostSpec {
            name,
            host: "localhost".into(),
            user: None,
            port: None,
            ssh_args: vec![],
            local: true,
            explicit,
            addr: "local".into(),
        }
    }

    /// True when `host` looks like an IP address (shown with its real hostname then).
    pub fn is_ip(&self) -> bool {
        self.host.contains(':')
            || self.host.split('.').count() == 4 && self.host.split('.').all(|p| p.parse::<u8>().is_ok())
    }
}

pub fn local_hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: buf is valid for buf.len() bytes; gethostname NUL-terminates on success.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if rc == 0 {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let h = String::from_utf8_lossy(&buf[..end]).to_string();
        if !h.is_empty() {
            return h.split('.').next().unwrap_or(&h).to_string();
        }
    }
    "localhost".into()
}

/// Parse one host entry.
pub fn parse(text: &str) -> Result<HostSpec, String> {
    let text = text.trim();
    let (name, rest) = split_name(text);
    let parts = split_words(rest)?;
    let Some((target, extra)) = parts.split_first() else {
        return Err("empty host entry".into());
    };
    let (user, host, port) = parse_target(target)?;
    let local = LOCAL_NAMES.contains(&host.to_ascii_lowercase().as_str())
        && user.is_none()
        && port.is_none()
        && extra.is_empty();
    if local {
        return Ok(HostSpec::local(name));
    }
    Ok(HostSpec {
        explicit: name.is_some(),
        name: name.unwrap_or_else(|| target.clone()),
        addr: host.clone(),
        host,
        user,
        port,
        ssh_args: extra.to_vec(),
        local: false,
    })
}

/// `"gpu-a = alice@h"` → `(Some("gpu-a"), "alice@h")`.  A `=` inside ssh options
/// (`-o ConnectTimeout=3`) is not a name because the left side contains spaces.
fn split_name(text: &str) -> (Option<String>, &str) {
    if let Some(eq) = text.find('=') {
        let left = text[..eq].trim();
        if !left.is_empty() && !left.contains(char::is_whitespace) && !left.contains('@') && !left.starts_with('-') {
            return (Some(left.to_string()), text[eq + 1..].trim());
        }
    }
    (None, text)
}

fn parse_target(t: &str) -> Result<(Option<String>, String, Option<u16>), String> {
    if t.matches(':').count() > 1 && !t.starts_with('[') && !t.contains('@') {
        return Ok((None, t.to_string(), None)); // bare IPv6
    }
    let (user, hp) = match t.split_once('@') {
        Some((u, rest)) if !u.is_empty() && !rest.contains('@') => (Some(u.to_string()), rest),
        Some(_) => return Err(format!("bad host {t:?} (expected [user@]host[:port])")),
        None => (None, t),
    };
    let (host, port) = if let Some(inner) = hp.strip_prefix('[') {
        let (h, after) = inner.split_once(']').ok_or_else(|| format!("bad host {t:?}: missing ']'"))?;
        let port = match after {
            "" => None,
            p => Some(p.strip_prefix(':').ok_or_else(|| format!("bad host {t:?}"))?),
        };
        (h.to_string(), port)
    } else if hp.matches(':').count() > 1 {
        (hp.to_string(), None)
    } else {
        match hp.split_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (hp.to_string(), None),
        }
    };
    if host.is_empty() || host.contains(char::is_whitespace) || host.contains(['[', ']']) {
        return Err(format!("bad host {t:?}"));
    }
    let port = match port {
        None => None,
        Some(p) => match p.parse::<u16>() {
            Ok(n) if n > 0 => Some(n),
            _ => return Err(format!("bad port in {t:?}")),
        },
    };
    Ok((user, host, port))
}

/// POSIX-ish word splitting: whitespace, '…', "…" and backslash escapes.
pub fn split_words(s: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(x) => cur.push(x),
                        None => return Err(format!("unterminated quote in {s:?}")),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => cur.push(chars.next().ok_or_else(|| format!("bad escape in {s:?}"))?),
                        Some(x) => cur.push(x),
                        None => return Err(format!("unterminated quote in {s:?}")),
                    }
                }
            }
            '\\' => {
                in_word = true;
                cur.push(chars.next().ok_or_else(|| format!("bad escape in {s:?}"))?);
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    Ok(words)
}

/// Read a plain hosts file: one entry per line, `#` comments.
pub fn load_hosts_file(path: &Path) -> Result<Vec<HostSpec>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        out.push(parse(line).map_err(|e| format!("{}:{}: {e}", path.display(), i + 1))?);
    }
    Ok(out)
}

/// Shell-style glob with `*` and `?`.
pub fn glob_match(pat: &str, s: &str) -> bool {
    fn rec(p: &[char], s: &[char]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some('*'), _) => rec(&p[1..], s) || (!s.is_empty() && rec(p, &s[1..])),
            (Some('?'), Some(_)) => rec(&p[1..], &s[1..]),
            (Some(a), Some(b)) if a == b => rec(&p[1..], &s[1..]),
            _ => false,
        }
    }
    let p: Vec<char> = pat.chars().collect();
    let s: Vec<char> = s.chars().collect();
    rec(&p, &s)
}

/// Concrete `Host` aliases (no wildcards) from `~/.ssh/config`, following `Include`.
pub fn ssh_config_aliases(patterns: &str) -> Vec<String> {
    fn read(path: &Path, depth: u32, seen: &mut Vec<PathBuf>, out: &mut Vec<String>) {
        if depth > 8 || seen.iter().any(|p| p == path) {
            return;
        }
        seen.push(path.to_path_buf());
        let Ok(text) = std::fs::read_to_string(path) else { return };
        let ssh_dir = home().join(".ssh");
        for line in text.lines() {
            let line = line.trim();
            let Some((key, val)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else { continue };
            let val = val.split('#').next().unwrap_or("").trim();
            match key.to_ascii_lowercase().as_str() {
                "include" => {
                    for pat in split_words(val).unwrap_or_default() {
                        let pat = expand_tilde(&pat);
                        let full = if Path::new(&pat).is_absolute() { PathBuf::from(&pat) } else { ssh_dir.join(&pat) };
                        for p in glob_paths(&full) {
                            read(&p, depth + 1, seen, out);
                        }
                    }
                }
                "host" => {
                    for alias in split_words(val).unwrap_or_default() {
                        if !alias.contains(['*', '?', '!']) && !out.contains(&alias) {
                            out.push(alias);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    read(&home().join(".ssh/config"), 0, &mut Vec::new(), &mut out);
    let pats: Vec<&str> = patterns.split(',').filter(|p| !p.is_empty()).collect();
    out.into_iter().filter(|a| pats.iter().any(|p| glob_match(p, a))).collect()
}

fn glob_paths(full: &Path) -> Vec<PathBuf> {
    let name = full.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if !name.contains(['*', '?']) {
        return vec![full.to_path_buf()];
    }
    let dir = full.parent().unwrap_or(Path::new("."));
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| glob_match(&name, &e.file_name().to_string_lossy()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

pub fn expand_tilde(p: &str) -> String {
    match p.strip_prefix("~/") {
        Some(rest) => home().join(rest).to_string_lossy().to_string(),
        None => p.to_string(),
    }
}

/// Show the real `HostName` of ssh aliases (`ssh -G` is local and instant).
pub fn resolve_addresses(specs: &mut [HostSpec]) {
    let jobs: Vec<(usize, std::thread::JoinHandle<Option<String>>)> = specs
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.local && !s.is_ip())
        .map(|(i, s)| {
            let mut args = vec!["-G".to_string()];
            args.extend(s.ssh_args.iter().cloned());
            args.push(s.host.clone());
            (i, std::thread::spawn(move || ssh_g_hostname(&args)))
        })
        .collect();
    for (i, j) in jobs {
        if let Ok(Some(h)) = j.join() {
            specs[i].addr = h;
        }
    }
}

fn ssh_g_hostname(args: &[String]) -> Option<String> {
    let mut child = Command::new("ssh")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    use std::io::Read;
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    out.lines().find_map(|l| l.strip_prefix("hostname ").map(|h| h.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms() {
        let s = parse("10.0.0.1").unwrap();
        assert_eq!(
            (s.name.as_str(), s.host.as_str(), s.user.clone(), s.port, s.local, s.explicit),
            ("10.0.0.1", "10.0.0.1", None, None, false, false)
        );
        assert!(s.is_ip());
        let s = parse("gpu-a = alice@10.0.0.7:2222").unwrap();
        assert_eq!(
            (s.name.as_str(), s.host.as_str(), s.user.as_deref(), s.port, s.explicit),
            ("gpu-a", "10.0.0.7", Some("alice"), Some(2222), true)
        );
        let s = parse("b=bastion-host -J jump -i '/path with space/key'").unwrap();
        assert_eq!(s.ssh_args, vec!["-J", "jump", "-i", "/path with space/key"]);
        let s = parse("10.0.0.1 -o ConnectTimeout=3").unwrap();
        assert_eq!((s.name.as_str(), s.ssh_args.len()), ("10.0.0.1", 2));
        let s = parse("[fe80::1]:22").unwrap();
        assert_eq!((s.host.as_str(), s.port), ("fe80::1", Some(22)));
        let s = parse("fe80::1").unwrap();
        assert_eq!((s.host.as_str(), s.port), ("fe80::1", None));
        assert!(parse("local").unwrap().local);
        assert!(parse("localhost").unwrap().local);
        assert!(!parse("localhost:2222").unwrap().local);
        assert!(!parse("gpu01_wk").unwrap().is_ip());
    }

    #[test]
    fn rejects() {
        for bad in ["", "a@b@c", "host:99999", "host:0", "x = 'unterminated", "[::1"] {
            assert!(parse(bad).is_err(), "{bad:?} should fail");
        }
    }

    #[test]
    fn globbing() {
        assert!(glob_match("gpu*", "gpu01"));
        assert!(glob_match("*", "anything"));
        assert!(glob_match("h?00", "h100"));
        assert!(!glob_match("gpu*", "cpu01"));
    }
}
