//! Sudo/root authentication helpers shared by the TUI password prompt and the
//! GUI authentication dialog.
//!
//! This module contains no UI framework code — front-ends own their own
//! widgets/state and call into these functions to perform the actual
//! authentication.

use anyhow::Result;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

/// Process-wide cache of the last successfully-validated sudo password.
///
/// GUI front-ends have no controlling TTY, so `sudo`'s own ticket cache
/// (normally keyed per-TTY/session) is not a reliable way to reuse
/// credentials across the separate `sudo` child processes spawned for each
/// cleaner — `sudo -n <cmd>` can fail even immediately after a successful
/// [`authenticate_sudo`] call, depending on the platform's sudoers
/// configuration. Caching the raw password here lets
/// [`crate::utils::execute_with_sudo`] re-authenticate every single
/// privileged command the same reliable way `authenticate_sudo` itself
/// does (piping it to `sudo -S`), instead of depending on ticket reuse.
fn password_cell() -> &'static Mutex<Option<String>> {
    static CELL: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(None))
}

/// Cache a validated sudo password for later privileged commands to reuse.
pub fn cache_sudo_password(password: String) {
    if let Ok(mut guard) = password_cell().lock()
        && let Some(old) = guard.replace(password)
    {
        wipe(old);
    }
}

/// Best-effort overwrite of a password buffer before it is freed, so it
/// doesn't linger in freed heap memory. Volatile writes stop the compiler
/// from eliding the (otherwise dead) stores.
#[allow(
    unsafe_code,
    reason = "zeroes the password bytes in place before the String is dropped"
)]
fn wipe(mut s: String) {
    // SAFETY: all-zero bytes are valid UTF-8, so the String stays valid.
    unsafe {
        for b in s.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
}

/// Clear any cached sudo password (call once a run finishes, the dialog is
/// cancelled, or the app is closing).
pub fn clear_cached_sudo_password() {
    if let Ok(mut guard) = password_cell().lock()
        && let Some(old) = guard.take()
    {
        wipe(old);
    }
}

/// Return a clone of the cached sudo password, if one is set.
pub fn cached_sudo_password() -> Option<String> {
    password_cell().lock().ok().and_then(|guard| guard.clone())
}

/// Why a sudo password check did not succeed — so the UI can say what really happened
/// instead of "incorrect password" for everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthFailure {
    /// sudo rejected the password.
    WrongPassword,
    /// The account is locked after too many failed attempts (PAM `pam_faillock` /
    /// `pam_tally2`): even the right password fails until the lock expires.
    LockedOut,
    /// This user may not use sudo at all.
    NotAllowed,
    /// sudo refused for another reason; its own message is kept.
    Other(String),
    /// Not even asked: after [`SudoGate`]'s wrong passwords in a row, password checks pause
    /// for this many seconds, so the next typo can't lock the account in `pam_faillock`.
    Paused(u64),
}

impl AuthFailure {
    /// A message for the password dialog.
    pub fn message(&self) -> String {
        match self {
            Self::WrongPassword => "Incorrect password. Please try again.".to_string(),
            Self::LockedOut => "Your account is temporarily locked after too many failed sudo \
                attempts — even the right password is refused until the lock expires (usually \
                10 minutes). `faillock --user $USER --reset` clears it."
                .to_string(),
            Self::NotAllowed => "This user is not allowed to use sudo.".to_string(),
            Self::Other(m) => format!("sudo refused: {m}"),
            Self::Paused(secs) => format!(
                "{WRONG_IN_A_ROW} wrong passwords in a row: try again in {secs} s. Most systems \
                 lock the account (pam_faillock) after 3 wrong ones, so check the keyboard \
                 layout and Caps Lock first."
            ),
        }
    }
}

/// Classify sudo's error output after a failed `sudo -S -v`.
pub fn classify_sudo_failure(stderr: &str) -> AuthFailure {
    let s = stderr.to_ascii_lowercase();
    if s.contains("account locked")
        || s.contains("account is locked")
        || s.contains("the account is locked")
        || s.contains("maximum number of tries exceeded")
        || s.contains("faillock")
    {
        AuthFailure::LockedOut
    } else if s.contains("not in the sudoers")
        || s.contains("is not allowed to run sudo")
        || s.contains("may not run sudo")
    {
        AuthFailure::NotAllowed
    } else if s.is_empty()
        || s.contains("incorrect password")
        || s.contains("sorry, try again")
        || s.contains("authentication failure")
    {
        AuthFailure::WrongPassword
    } else {
        AuthFailure::Other(stderr.trim().lines().last().unwrap_or("").to_string())
    }
}

/// Check `password` with sudo **once** and say why it failed.
///
/// `sudo -S -v -p ''` reads exactly one line: no prompt text is mixed into the output,
/// and stdin is closed after the password, so sudo does not retry with empty input —
/// every retry would count as another failure towards a `pam_faillock` lockout. A
/// trailing newline or carriage return the user's input picked up is not part of the
/// password. On success the password is cached for later privileged commands (see
/// [`cache_sudo_password`]).
///
/// Every front-end goes through the process-wide [`SudoGate`], so the TUI, the GUI and the
/// web UI pause after the same number of wrong passwords.
pub fn check_sudo_password(password: &str) -> Result<std::result::Result<(), AuthFailure>> {
    let password = password.trim_end_matches(['\r', '\n']);
    let r = sudo_gate().check(|| check_password_with("sudo", password))?;
    if r.is_ok() {
        cache_sudo_password(password.to_string());
    }
    Ok(r)
}

/// Wrong passwords in a row before [`SudoGate`] pauses (one less than the usual
/// `pam_faillock` `deny = 3`, so a pause comes before the account lock).
pub const WRONG_IN_A_ROW: u32 = 2;
/// How long [`SudoGate`] pauses.
pub const PAUSE: std::time::Duration = std::time::Duration::from_secs(30);

/// Counts wrong sudo passwords and pauses checking after [`WRONG_IN_A_ROW`] of them, for
/// [`PAUSE`]: a circuit breaker (church) on a clock passed in. Only a wrong password
/// counts; a locked or refused account does not (retrying can't help it either), and a
/// right one resets the count.
pub struct SudoGate {
    breaker: crate::resilience::CircuitBreaker,
    clock: crate::resilience::SharedClock,
    opened_at: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl std::fmt::Debug for SudoGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SudoGate")
            .field("state", &self.breaker.state())
            .finish_non_exhaustive()
    }
}

impl SudoGate {
    /// A gate on `clock`.
    pub fn new(clock: crate::resilience::SharedClock) -> Self {
        use crate::resilience::{CircuitBreaker, CircuitBreakerConfig, CircuitState};
        let breaker = CircuitBreaker::new(
            CircuitBreakerConfig {
                failure_threshold: WRONG_IN_A_ROW,
                reset_timeout: PAUSE,
                // After the pause one try; a wrong one pauses again at once.
                half_open_success_threshold: 1,
                half_open_max_calls: 1,
            },
            std::sync::Arc::clone(&clock),
        );
        let opened_at = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (at, c) = (
            std::sync::Arc::clone(&opened_at),
            std::sync::Arc::clone(&clock),
        );
        breaker.add_listener(move |_, new| {
            if new == CircuitState::Open {
                at.store(c.now_ms(), std::sync::atomic::Ordering::SeqCst);
            }
        });
        Self {
            breaker,
            clock,
            opened_at,
        }
    }

    /// Run `check` (one sudo attempt) unless the gate is paused.
    pub fn check(
        &self,
        check: impl Fn() -> Result<std::result::Result<(), AuthFailure>> + Send + Sync,
    ) -> Result<std::result::Result<(), AuthFailure>> {
        use crate::resilience::{Policy, Rejected, run_now};
        // Only a wrong password is a failure for the breaker; anything else (accepted,
        // a locked account, sudo not starting) passes through without counting.
        struct Wrong;
        let r: std::result::Result<Result<std::result::Result<(), AuthFailure>>, Rejected<Wrong>> =
            run_now(self.breaker.execute(|| async {
                match check() {
                    Ok(Err(AuthFailure::WrongPassword)) => Err(Rejected::Failed(Wrong)),
                    other => Ok(other),
                }
            }));
        match r {
            Ok(v) => v,
            Err(Rejected::Failed(Wrong)) => Ok(Err(AuthFailure::WrongPassword)),
            Err(_) => Ok(Err(AuthFailure::Paused(self.seconds_left()))),
        }
    }

    /// Seconds until the next try is allowed (0 when not paused).
    pub fn seconds_left(&self) -> u64 {
        use crate::resilience::CircuitState;
        if self.breaker.state() != CircuitState::Open {
            return 0;
        }
        let pause = u64::try_from(PAUSE.as_millis()).unwrap_or(u64::MAX);
        let since = self
            .clock
            .now_ms()
            .saturating_sub(self.opened_at.load(std::sync::atomic::Ordering::SeqCst));
        pause.saturating_sub(since).div_ceil(1000).max(1)
    }

    /// Wrong passwords counted in a row.
    pub fn wrong_in_a_row(&self) -> u32 {
        self.breaker.failures()
    }
}

/// The gate all front-ends share in this process.
pub fn sudo_gate() -> &'static SudoGate {
    static GATE: OnceLock<SudoGate> = OnceLock::new();
    GATE.get_or_init(|| SudoGate::new(crate::resilience::system_clock()))
}

/// [`check_sudo_password`] against any `sudo`-compatible program (tests pass a fake one,
/// so no real failed login is ever recorded). Does not touch the password cache.
fn check_password_with(
    program: impl AsRef<std::ffi::OsStr>,
    password: &str,
) -> Result<std::result::Result<(), AuthFailure>> {
    let password = password.trim_end_matches(['\r', '\n']);
    let mut child = Command::new(program)
        .args(["-S", "-v", "-p", ""])
        // sudo's messages must be parseable whatever the user's language.
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "{password}")?;
        // dropping stdin here closes it: sudo cannot read a second (empty) attempt
    }
    let out = child.wait_with_output()?;
    if out.status.success() {
        return Ok(Ok(()));
    }
    Ok(Err(classify_sudo_failure(&String::from_utf8_lossy(
        &out.stderr,
    ))))
}

/// [`check_sudo_password`] as a yes/no: `Ok(true)` accepted, `Ok(false)` refused for any
/// reason, `Err` if `sudo` could not be run at all.
pub fn authenticate_sudo(password: &str) -> Result<bool> {
    Ok(check_sudo_password(password)?.is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gate_pauses_after_wrong_passwords_and_only_wrong_ones_count() {
        let (clock, shared) = crate::resilience::manual_clock();
        let gate = SudoGate::new(shared);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let answer = |a: std::result::Result<(), AuthFailure>| {
            let calls = &calls;
            move || {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(a.clone())
            }
        };
        // Locked / refused accounts don't count; neither does sudo failing to start.
        assert_eq!(
            gate.check(answer(Err(AuthFailure::LockedOut))).unwrap(),
            Err(AuthFailure::LockedOut)
        );
        assert!(gate.check(|| Err(anyhow::anyhow!("no sudo"))).is_err());
        assert_eq!(gate.wrong_in_a_row(), 0);
        // Two wrong ones in a row pause: the third is not even asked.
        for _ in 0..WRONG_IN_A_ROW {
            assert_eq!(
                gate.check(answer(Err(AuthFailure::WrongPassword))).unwrap(),
                Err(AuthFailure::WrongPassword)
            );
        }
        let before = calls.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            gate.check(answer(Ok(()))).unwrap(),
            Err(AuthFailure::Paused(30))
        );
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            before,
            "sudo not run"
        );
        clock.advance_ms(29_500);
        assert_eq!(gate.seconds_left(), 1);
        assert!(AuthFailure::Paused(1).message().contains("1 s"));
        // After the pause: one try. Wrong again pauses again at once.
        clock.advance_ms(600);
        assert_eq!(
            gate.check(answer(Err(AuthFailure::WrongPassword))).unwrap(),
            Err(AuthFailure::WrongPassword)
        );
        assert!(matches!(
            gate.check(answer(Ok(()))).unwrap(),
            Err(AuthFailure::Paused(_))
        ));
        // Right after the next pause: accepted, and the count starts over.
        clock.advance_ms(30_001);
        assert_eq!(gate.check(answer(Ok(()))).unwrap(), Ok(()));
        assert_eq!(gate.wrong_in_a_row(), 0);
        assert_eq!(gate.seconds_left(), 0);
        assert_eq!(
            gate.check(answer(Err(AuthFailure::WrongPassword))).unwrap(),
            Err(AuthFailure::WrongPassword),
            "one wrong after a success does not pause"
        );
        assert_eq!(gate.check(answer(Ok(()))).unwrap(), Ok(()));
    }

    /// A fake `sudo` script: reads one line from stdin like `sudo -S -v`, then runs `body`.
    /// Never touches the real sudo, so no failed login counts towards `pam_faillock`.
    #[cfg(unix)]
    fn fake_sudo(dir: &std::path::Path, body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("sudo");
        std::fs::write(&p, format!("#!/bin/sh\nread pw\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    #[cfg(unix)]
    fn fake_sudo_accepts_rejects_and_classifies() {
        let t = tempfile::tempdir().unwrap();
        let ok = fake_sudo(
            t.path(),
            "[ \"$pw\" = secret ] && exit 0\necho 'Sorry, try again.' >&2\nexit 1",
        );
        assert!(check_password_with(&ok, "secret\r\n").unwrap().is_ok());
        assert_eq!(
            check_password_with(&ok, "wrong").unwrap(),
            Err(AuthFailure::WrongPassword)
        );
        let nope = fake_sudo(t.path(), "echo 'x is not in the sudoers file' >&2\nexit 1");
        assert_eq!(
            check_password_with(&nope, "a").unwrap(),
            Err(AuthFailure::NotAllowed)
        );
    }

    #[test]
    #[cfg(unix)]
    fn missing_sudo_binary_is_an_error_not_a_panic() {
        assert!(check_password_with("/nonexistent/sudo", "a").is_err());
    }

    #[test]
    fn sudo_failures_are_told_apart() {
        use AuthFailure::*;
        assert_eq!(
            classify_sudo_failure("Sorry, try again.\nsudo: 1 incorrect password attempt\n"),
            WrongPassword
        );
        assert_eq!(classify_sudo_failure(""), WrongPassword);
        assert_eq!(
            classify_sudo_failure(
                "sudo: pam_faillock(sudo:auth): Consecutive login failures for user sorin account temporarily locked\nsudo: account locked\n"
            ),
            LockedOut
        );
        assert_eq!(
            classify_sudo_failure("The account is locked due to 3 failed logins.\n"),
            LockedOut
        );
        assert_eq!(
            classify_sudo_failure(
                "sorin is not in the sudoers file.  This incident will be reported.\n"
            ),
            NotAllowed
        );
        assert_eq!(
            classify_sudo_failure("sudo: a terminal is required to read the password\n"),
            Other("sudo: a terminal is required to read the password".into())
        );
        assert!(LockedOut.message().contains("faillock"));
        assert_eq!(
            WrongPassword.message(),
            "Incorrect password. Please try again."
        );
    }

    #[test]
    fn cached_sudo_password_round_trips_and_clears() {
        // Single test exercising cache/get/clear in sequence against the
        // process-global cell, since running separate tests concurrently
        // against shared global state would race.
        clear_cached_sudo_password();
        assert_eq!(cached_sudo_password(), None);

        cache_sudo_password("hunter2".to_string());
        assert_eq!(cached_sudo_password().as_deref(), Some("hunter2"));

        // Caching again overwrites, it doesn't accumulate.
        cache_sudo_password("new-password".to_string());
        assert_eq!(cached_sudo_password().as_deref(), Some("new-password"));

        clear_cached_sudo_password();
        assert_eq!(cached_sudo_password(), None);

        // Clearing an already-empty cache is a harmless no-op.
        clear_cached_sudo_password();
        assert_eq!(cached_sudo_password(), None);
    }
}
