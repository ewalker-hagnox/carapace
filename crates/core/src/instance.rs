//! One Carapace per app home: an exclusive lock on a file in it, held while the process runs.
//! Two processes over the same home would overwrite each other's `data.json` and
//! `settings.toml`, and resume the same transfer.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// Stays in the app home; only the lock on it means something.
pub const LOCK_FILE: &str = "instance.lock";

/// Passed to the executable an update starts, while the one it replaces is still exiting.
pub const AFTER_UPDATE_ARG: &str = "--after-update";

const POLL: Duration = Duration::from_millis(50);

/// Released when dropped, and by the operating system when the process ends, however it ends.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

#[derive(Debug)]
pub enum Acquire {
    Held(InstanceLock),
    /// Another process holds it.
    AlreadyHeld,
    /// No lock can be taken here (file system without locks, unwritable home). The caller
    /// starts without one: the user is never locked out.
    Unavailable(io::Error),
}

/// Locks `home`, creating it when missing. While another process holds the lock, tries again
/// for `wait`.
pub fn acquire(home: &Path, wait: Duration) -> Acquire {
    let file = match open(home) {
        Ok(file) => file,
        Err(e) => return Acquire::Unavailable(e),
    };
    let deadline = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Acquire::Held(InstanceLock { _file: file }),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(POLL),
            Err(TryLockError::WouldBlock) => return Acquire::AlreadyHeld,
            Err(TryLockError::Error(e)) => return Acquire::Unavailable(e),
        }
    }
}

fn open(home: &Path) -> io::Result<File> {
    fs::create_dir_all(home)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(home.join(LOCK_FILE))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Read as _};
    use std::process::{Child, Command, Stdio};

    use super::*;

    const CHILD_HOME: &str = "CARAPACE_TEST_LOCK_HOME";
    const CHILD_HOLDS: &str = "lock held by the child";
    const CHILD_IDLES: &str = "CARAPACE_TEST_LOCK_IDLE";

    fn held(home: &Path, wait: Duration) -> InstanceLock {
        match acquire(home, wait) {
            Acquire::Held(lock) => lock,
            other => panic!("expected the lock, got {other:?}"),
        }
    }

    fn already_held(home: &Path) -> bool {
        matches!(acquire(home, Duration::ZERO), Acquire::AlreadyHeld)
    }

    #[test]
    fn a_second_handle_is_refused_until_the_first_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let first = held(dir.path(), Duration::ZERO);
        assert!(already_held(dir.path()));
        drop(first);
        held(dir.path(), Duration::ZERO);
    }

    #[test]
    fn each_home_has_its_own_lock() {
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        let _one = held(one.path(), Duration::ZERO);
        held(two.path(), Duration::ZERO);
    }

    #[test]
    fn a_missing_home_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("new").join("home");
        let _lock = held(&home, Duration::ZERO);
        assert!(home.join(LOCK_FILE).is_file());
    }

    #[test]
    fn the_wait_ends_as_soon_as_the_holder_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let first = held(dir.path(), Duration::ZERO);
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(first);
        });
        held(dir.path(), Duration::from_secs(20));
        release.join().unwrap();
    }

    #[test]
    fn the_wait_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let _first = held(dir.path(), Duration::ZERO);
        let started = Instant::now();
        let second = acquire(dir.path(), Duration::from_millis(200));
        assert!(matches!(second, Acquire::AlreadyHeld), "{second:?}");
        assert!(started.elapsed() >= Duration::from_millis(200));
    }

    #[test]
    fn a_home_that_cannot_hold_the_lock_does_not_count_as_taken() {
        let dir = tempfile::tempdir().unwrap();
        let not_a_dir = dir.path().join("file");
        fs::write(&not_a_dir, b"").unwrap();
        let got = acquire(&not_a_dir, Duration::ZERO);
        assert!(matches!(got, Acquire::Unavailable(_)), "{got:?}");
    }

    /// Run by the test below in a process of its own; does nothing otherwise.
    #[test]
    fn child_process_holding_the_lock() {
        let Some(home) = std::env::var_os(CHILD_HOME) else {
            return;
        };
        let _lock = held(Path::new(&home), Duration::ZERO);
        println!("{CHILD_HOLDS}");
        // Until the parent kills this process.
        let _ = std::io::stdin().read(&mut [0]);
    }

    /// A child that is killed when dropped, so a failed assertion leaves no process behind.
    struct Killed(Child);

    impl Drop for Killed {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Run by the test below in a process of its own; does nothing otherwise.
    #[test]
    fn child_process_outliving_the_lock() {
        if std::env::var_os(CHILD_IDLES).is_some() {
            let _ = std::io::stdin().read(&mut [0]);
        }
    }

    /// This test binary running only `test`, with `var` set.
    fn child(test: &str, var: &str, value: &Path) -> Killed {
        let (_, module) = module_path!().split_once("::").unwrap();
        Killed(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    &format!("{module}::{test}"),
                    "--exact",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(var, value)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        )
    }

    /// The update restart and external editors are started while the lock is held, and can
    /// outlive this process.
    #[test]
    fn a_child_process_does_not_keep_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let first = held(dir.path(), Duration::ZERO);
        let mut running = child("child_process_outliving_the_lock", CHILD_IDLES, dir.path());
        drop(first);
        held(dir.path(), Duration::ZERO);
        assert!(running.0.try_wait().unwrap().is_none(), "the child ended");
    }

    #[test]
    fn another_process_is_refused_and_a_killed_holder_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = child("child_process_holding_the_lock", CHILD_HOME, dir.path());
        let mut lines = BufReader::new(child.0.stdout.take().unwrap()).lines();
        // The harness may print the test name on the same line.
        assert!(
            lines.any(|line| line.unwrap().contains(CHILD_HOLDS)),
            "the child never took the lock"
        );
        assert!(already_held(dir.path()));
        child.0.kill().unwrap();
        child.0.wait().unwrap();
        // Windows may release the lock a moment after the process is gone.
        held(dir.path(), Duration::from_secs(20));
    }
}
