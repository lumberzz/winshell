//! `--supervisor` parent watchdog: spawns `--child`, restores Explorer's taskbar on
//! crashes, and restarts the child up to 3 times inside a rolling 30-second window.

use crate::cli::Cli;
use std::collections::VecDeque;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

/// Maximum child restarts allowed inside [`RESTART_WINDOW`].
pub const MAX_RESTARTS: usize = 3;
/// Rolling window for counting restarts.
pub const RESTART_WINDOW: Duration = Duration::from_secs(30);
/// Short delay before respawning a crashed child.
pub const RESTART_DELAY: Duration = Duration::from_millis(150);

/// Pure restart budget helper for testing.
pub struct RestartBudget {
    window: Duration,
    max_restarts: usize,
    attempts: VecDeque<Instant>,
}

impl RestartBudget {
    /// Creates a budget with the documented limits (3 restarts per 30 seconds).
    pub fn new() -> Self {
        Self {
            window: RESTART_WINDOW,
            max_restarts: MAX_RESTARTS,
            attempts: VecDeque::new(),
        }
    }

    /// Records an attempt at `now`; returns `false` when the restart limit is exceeded.
    pub fn try_record(&mut self, now: Instant) -> bool {
        while let Some(front) = self.attempts.front() {
            if now.duration_since(*front) > self.window {
                self.attempts.pop_front();
            } else {
                break;
            }
        }
        if self.attempts.len() >= self.max_restarts {
            return false;
        }
        self.attempts.push_back(now);
        true
    }
}

impl Default for RestartBudget {
    fn default() -> Self {
        Self::new()
    }
}

fn exit_code_from_i32(code: i32) -> ExitCode {
    match code {
        0 => ExitCode::SUCCESS,
        1..=255 => ExitCode::from(code as u8),
        _ => ExitCode::from(1),
    }
}

/// Runs the supervisor loop until the child exits successfully or the restart budget is spent.
pub fn run_supervisor(cli: &Cli) -> ExitCode {
    let executable = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("winshell supervisor: cannot resolve current executable: {error}");
            return ExitCode::from(1);
        }
    };
    let forwarded = cli.forwarded_child_args();
    let mut budget = RestartBudget::new();

    loop {
        let status = Command::new(&executable)
            .args(&forwarded)
            .arg("--child")
            .status();
        let exit_code = match status {
            Ok(status) => status.code().unwrap_or(1),
            Err(error) => {
                eprintln!("winshell supervisor: failed to spawn child: {error}");
                1
            }
        };

        // Always restore Explorer's taskbar after the child exits (crash, kill, or clean exit).
        shell_win32::explorer_bar::restore_explorer_taskbar();

        if exit_code == 0 {
            return ExitCode::SUCCESS;
        }

        let now = Instant::now();
        if !budget.try_record(now) {
            tracing::error!(
                exit_code,
                max_restarts = MAX_RESTARTS,
                window_secs = RESTART_WINDOW.as_secs(),
                "winshell child exited with code {exit_code}; restart limit ({MAX_RESTARTS} restarts in {}s) exceeded",
                RESTART_WINDOW.as_secs()
            );
            eprintln!(
                "winshell supervisor: child exited with code {exit_code}; restart limit exceeded, exiting"
            );
            return exit_code_from_i32(exit_code);
        }
        std::thread::sleep(RESTART_DELAY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_allows_three_restarts_in_window_then_denies() {
        let mut budget = RestartBudget::new();
        let start = Instant::now();
        assert!(budget.try_record(start));
        assert!(budget.try_record(start + Duration::from_secs(1)));
        assert!(budget.try_record(start + Duration::from_secs(2)));
        assert!(!budget.try_record(start + Duration::from_secs(3)));
    }

    #[test]
    fn budget_recovers_after_window_expires() {
        let mut budget = RestartBudget::new();
        let start = Instant::now();
        assert!(budget.try_record(start));
        assert!(budget.try_record(start + Duration::from_secs(1)));
        assert!(budget.try_record(start + Duration::from_secs(2)));
        assert!(!budget.try_record(start + Duration::from_secs(3)));
        // Once older attempts fall outside the 30-second window, a restart is allowed again.
        assert!(budget.try_record(start + Duration::from_secs(31) + Duration::from_millis(500)));
    }

    #[test]
    fn exit_codes_are_clamped_to_valid_range() {
        // Only a literal 0 maps to success; crash/NTSTATUS codes must never return 0.
        assert_eq!(exit_code_from_i32(0), ExitCode::SUCCESS);
        assert_eq!(exit_code_from_i32(1), ExitCode::from(1));
        assert_eq!(exit_code_from_i32(2), ExitCode::from(2));
        assert_eq!(exit_code_from_i32(255), ExitCode::from(255));
        assert_eq!(exit_code_from_i32(300), ExitCode::from(1));
        assert_eq!(exit_code_from_i32(-5), ExitCode::from(1));
        assert_eq!(exit_code_from_i32(-1073741819), ExitCode::from(1));
    }
}
