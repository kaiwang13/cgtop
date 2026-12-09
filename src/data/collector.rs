//! The remote side.  Nothing is installed on the servers: `bootstrap()` builds a
//! small POSIX-sh script that is fed to `ssh host 'sh -s'`.  It runs the python
//! collector (shipped base64-encoded in an environment variable, so `ps` on the
//! server shows only a one-line loader) or, without python, a pure-sh fallback.

use crate::util::base64;

/// Python 2.7/3.x collector: /proc, statvfs(/dev/shm), NVML via ctypes,
/// nvidia-smi and amdgpu sysfs fallbacks.  Exits as soon as its stdin closes.
pub const COLLECTOR_PY: &str = include_str!("../../assets/collector.py");
const BOOTSTRAP_SH: &str = include_str!("../../assets/bootstrap.sh");

pub fn bootstrap(interval: f64, force_sh: bool) -> Vec<u8> {
    BOOTSTRAP_SH
        .replace("@IV@", &format!("{interval}"))
        .replace("@PAYLOAD@", &base64(COLLECTOR_PY.as_bytes()))
        .replace("@SH@", if force_sh { "1" } else { "0" })
        .into_bytes()
}

#[cfg(test)]
mod tests {
    #[test]
    fn placeholders_are_filled() {
        let b = String::from_utf8(super::bootstrap(0.5, false)).unwrap();
        assert!(b.contains("CT_INTERVAL=0.5;"));
        assert!(!b.contains('@') || !b.contains("@PAYLOAD@"));
        assert!(b.contains("if [ \"0\" != 1 ]"));
    }

    #[test]
    fn collector_stays_python2_compatible() {
        let code: String =
            super::COLLECTOR_PY.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
        let src = code.as_str();
        for bad in ["nonlocal", ":=", "print("] {
            assert!(!src.contains(bad), "collector must not use {bad:?}");
        }
        // f-strings: an `f` prefix (not part of an identifier) directly before a quote
        let b = src.as_bytes();
        for i in 1..b.len() - 1 {
            let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
            if b[i] == b'f' && (b[i + 1] == b'"' || b[i + 1] == b'\'') && !ident(b[i - 1]) {
                panic!("f-string near byte {i}: {:?}", &src[i.saturating_sub(20)..i + 10]);
            }
        }
    }
}
