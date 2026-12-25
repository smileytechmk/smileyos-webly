//! Gives up access to the computer before the first byte of a page arrives. The pipes to the host
//! stay open, everything else is refused: files, network, other programs and system services.
use std::ffi::{c_char, c_int, CStr, CString};

/// Letters that Arial lacks come from this system font, which is opened on first use.
const PROFILE: &str = r#"(version 1)
(deny default)
(allow file-read* (literal "/System/Library/Fonts/Apple Symbols.ttf"))
"#;

// In libSystem. Apple marks it deprecated without offering another way for a process to confine
// itself. Browsers rely on the same mechanism.
extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(error: *mut c_char);
}

/// There is no way back. After an error the process must not read a page.
pub fn enter() -> Result<(), String> {
    apply(PROFILE)
}
fn apply(profile: &str) -> Result<(), String> {
    let profile = CString::new(profile).map_err(|e| e.to_string())?;
    let mut error = std::ptr::null_mut();
    // SAFETY: both pointers are valid for the call. The message is copied before it is freed.
    unsafe {
        if sandbox_init(profile.as_ptr(), 0, &mut error) == 0 {
            return Ok(());
        }
        let mut message = String::from("no sandbox");
        if !error.is_null() {
            message = CStr::from_ptr(error).to_string_lossy().into_owned();
            sandbox_free_error(error);
        }
        Err(message)
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind::PermissionDenied;
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::os::unix::process::CommandExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::process::Command;
    use std::{env, fs, io};

    const MODE: &str = "WEBLY_SANDBOX_PROBE";

    /// What a page that took over the renderer would try.
    fn attempts(dir: &Path, port: u16) -> Vec<(&'static str, io::Result<()>)> {
        vec![
            ("read a file", fs::read(dir.join("secret")).map(drop)),
            ("look at a file", fs::metadata(dir.join("secret")).map(drop)),
            ("list a folder", fs::read_dir(dir).map(drop)),
            ("list the home folder", fs::read_dir(env::var("HOME").unwrap()).map(drop)),
            ("read a system file", fs::read("/etc/hosts").map(drop)),
            ("write a file", fs::write(dir.join("new"), "x")),
            ("change a file", fs::OpenOptions::new().append(true).open(dir.join("secret")).map(drop)),
            ("rename a file", fs::rename(dir.join("a"), dir.join("b"))),
            ("delete a file", fs::remove_file(dir.join("old"))),
            ("connect", TcpStream::connect(("127.0.0.1", port)).map(drop)),
            ("accept connections", TcpListener::bind("127.0.0.1:0").map(drop)),
            ("send a datagram", UdpSocket::bind("127.0.0.1:0")
                .and_then(|s| s.send_to(b"x", ("127.0.0.1", port))).map(drop)),
            ("reach a local service", UnixStream::connect(dir.join("socket")).map(drop)),
            ("start a program", Command::new("/usr/bin/true").status().map(drop)),
        ]
    }

    /// Runs in a process of its own, started by the test below.
    #[test]
    fn probe() {
        let Ok(mode) = env::var(MODE) else { return };
        let dir = env::var("WEBLY_SANDBOX_DIR").unwrap();
        let port = env::var("WEBLY_SANDBOX_PORT").unwrap().parse().unwrap();
        if mode == "confined" {
            super::enter().unwrap();
            // Asking for more afterwards may be accepted, but must not give anything back.
            let _ = super::apply("(version 1)(allow default)");
        }
        for (what, result) in attempts(Path::new(&dir), port) {
            match (mode.as_str(), result) {
                ("confined", Err(e)) if e.kind() == PermissionDenied => {}
                ("open", Ok(())) => {}
                (_, result) => panic!("{mode}: {what}: {result:?}"),
            }
        }
        // Still needed: the symbol font, memory and random numbers for hash maps.
        assert!(!fs::read("/System/Library/Fonts/Apple Symbols.ttf").unwrap().is_empty());
        assert_eq!(vec![1u8; 64 << 20].iter().map(|&b| b as usize).sum::<usize>(), 64 << 20);
        assert_eq!(std::collections::HashMap::from([(1, 2)])[&1], 2);
        println!("PROBED {mode}");
        // Without the sandbox this process turns into the other program and does not return.
        let error = Command::new("/usr/bin/true").exec();
        assert!(mode == "confined" && error.kind() == PermissionDenied, "{mode}: exec: {error:?}");
    }

    #[test]
    fn confined_process_cannot_reach_the_computer() {
        // The open run shows that each attempt works without the sandbox.
        for mode in ["open", "confined"] {
            let dir = env::temp_dir().join(format!("webly-{mode}-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            for name in ["secret", "a", "old"] {
                fs::write(dir.join(name), "private").unwrap();
            }
            let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
            let _unix = UnixListener::bind(dir.join("socket")).unwrap();
            let out = Command::new(env::current_exe().unwrap())
                .args(["--exact", "sandbox::tests::probe", "--nocapture"])
                .env(MODE, mode)
                .env("WEBLY_SANDBOX_DIR", &dir)
                .env("WEBLY_SANDBOX_PORT", tcp.local_addr().unwrap().port().to_string())
                .output()
                .unwrap();
            fs::remove_dir_all(&dir).unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && said.contains(&format!("PROBED {mode}")),
                "{said}{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}
