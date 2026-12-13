//! Runs a console program where none of its windows can be seen, and captures its stdout.
//!
//! `CREATE_NO_WINDOW` alone is not enough for agy: it starts helper processes (an updater,
//! MCP servers) that can open windows of their own, which flash on screen. Here the program
//! and every process it starts run on a desktop that is never shown, inside a job object
//! that kills them all once the run is over.

use std::fs::File;
use std::io::Read;
use std::os::windows::io::FromRawHandle;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation, WAIT_OBJECT_0,
};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::StationsAndDesktops::{CloseDesktop, CreateDesktopW, DESKTOP_CONTROL_FLAGS};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
    GetExitCodeProcess, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOW,
    WaitForSingleObject,
};
use windows::core::{PCWSTR, PWSTR};

const DESKTOP: &str = "usage-meter-hidden";
/// `GENERIC_ALL`: the processes started on the desktop need full access to it.
const DESKTOP_ACCESS: u32 = 0x1000_0000;
/// Output past this size is not read: a usage report is a few KiB.
const MAX_OUTPUT: u64 = 1024 * 1024;

/// What to run. `command_line` is searched on PATH like a shell would.
pub struct HiddenCommand<'a> {
    pub command_line: &'a str,
    /// Added to (or replacing in) the inherited environment.
    pub env: &'a [(&'a str, &'a str)],
    pub current_dir: &'a Path,
    pub timeout: Duration,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Output {
    pub exit_code: u32,
    pub stdout: String,
}

/// Why a hidden run gave no output.
#[derive(Debug, PartialEq, Eq)]
pub enum RunError {
    /// The program could not be started (not installed, not on PATH, no desktop).
    NotStarted,
    /// It did not finish in time and was killed.
    TimedOut,
}

/// Runs the command on a hidden desktop, waits at most `timeout` and returns its stdout.
/// Every process it started is killed before this returns.
pub fn run(command: &HiddenCommand) -> Result<Output, RunError> {
    let desktop_name = wide(DESKTOP);
    // SAFETY: the name buffer lives until the call returns; the handle is closed below.
    let desktop = unsafe {
        CreateDesktopW(
            PCWSTR(desktop_name.as_ptr()),
            PCWSTR::null(),
            None,
            DESKTOP_CONTROL_FLAGS(0),
            DESKTOP_ACCESS,
            None,
        )
    }
    .map_err(|_| RunError::NotStarted)?;
    let result = run_on(desktop_name, command);
    // SAFETY: `desktop` came from CreateDesktopW and is closed once.
    let _ = unsafe { CloseDesktop(desktop) };
    result
}

/// Owns a handle and closes it on drop.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            // SAFETY: the handle is owned by this value and closed exactly once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

fn run_on(mut desktop_name: Vec<u16>, command: &HiddenCommand) -> Result<Output, RunError> {
    let job = kill_on_close_job().ok_or(RunError::NotStarted)?;
    let (read, write) = stdout_pipe().ok_or(RunError::NotStarted)?;

    let mut command_line = wide(command.command_line);
    let mut environment = environment_block(command.env);
    let current_dir = wide(&command.current_dir.to_string_lossy());
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(desktop_name.as_mut_ptr()),
        dwFlags: STARTF_USESTDHANDLES,
        // No stdin and no stderr: agy must not wait for input, and stderr would mix into the JSON.
        hStdOutput: write.0,
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: every buffer is NUL-terminated and outlives the call; the command line buffer is
    // ours and mutable as CreateProcessW requires. Only the pipe's write end is inheritable.
    unsafe {
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(command_line.as_mut_ptr())),
            None,
            None,
            true,
            CREATE_NO_WINDOW | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
            Some(environment.as_mut_ptr().cast()),
            PCWSTR(current_dir.as_ptr()),
            &startup,
            &mut process,
        )
    }
    .map_err(|_| RunError::NotStarted)?;
    let process_handle = Owned(process.hProcess);
    let thread_handle = Owned(process.hThread);
    // Our copy of the write end must go, or the reader never sees the end of the output.
    drop(write);

    // SAFETY: the handles are valid; the process starts only after it is in the job, so
    // nothing it spawns can escape the job.
    unsafe {
        if AssignProcessToJobObject(job.0, process_handle.0).is_err() {
            drop(job); // kills the suspended process
            return Err(RunError::NotStarted);
        }
        ResumeThread(thread_handle.0);
    }
    drop(thread_handle);

    let output = read_in_background(read);
    let millis = u32::try_from(command.timeout.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: `process_handle` is a valid process handle.
    let exited = unsafe { WaitForSingleObject(process_handle.0, millis) } == WAIT_OBJECT_0;
    let mut exit_code = 0;
    // SAFETY: as above; `exit_code` outlives the call.
    let have_code = exited && unsafe { GetExitCodeProcess(process_handle.0, &mut exit_code) }.is_ok();
    // Closing the job kills agy (if still running) and everything it started. Their copies of
    // the pipe close with them, so the reader below always finishes.
    drop(job);
    if !exited {
        return Err(RunError::TimedOut);
    }
    let stdout = output
        .recv_timeout(Duration::from_secs(5))
        .unwrap_or_default();
    if !have_code {
        return Err(RunError::NotStarted);
    }
    Ok(Output { exit_code, stdout })
}

fn kill_on_close_job() -> Option<Owned> {
    // SAFETY: an unnamed job with default security; the limit struct outlives the call.
    unsafe {
        let job = Owned(CreateJobObjectW(None, PCWSTR::null()).ok()?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
        .ok()?;
        Some(job)
    }
}

/// A pipe whose write end the child inherits and whose read end stays ours.
fn stdout_pipe() -> Option<(Owned, Owned)> {
    let inheritable = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        bInheritHandle: true.into(),
        ..Default::default()
    };
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    // SAFETY: the out pointers and attributes are valid for the call.
    unsafe {
        CreatePipe(&mut read, &mut write, Some(&inheritable), 0).ok()?;
        let (read, write) = (Owned(read), Owned(write));
        SetHandleInformation(read.0, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)).ok()?;
        Some((read, write))
    }
}

/// Reads the pipe to its end on another thread, so a full pipe cannot block the child.
fn read_in_background(read: Owned) -> mpsc::Receiver<String> {
    let handle = read.0;
    std::mem::forget(read);
    // SAFETY: ownership of the read end moves into the File, which closes it.
    let file = unsafe { File::from_raw_handle(handle.0) };
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = file.take(MAX_OUTPUT).read_to_end(&mut bytes);
        let _ = sender.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    receiver
}

/// This process's environment with `overrides` applied, as a sorted UTF-16 block.
fn environment_block(overrides: &[(&str, &str)]) -> Vec<u16> {
    let mut vars: Vec<(String, String)> = std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .filter(|(k, _)| !overrides.iter().any(|(o, _)| o.eq_ignore_ascii_case(k)))
        .collect();
    vars.extend(overrides.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    // Windows expects the block sorted by name, ignoring case.
    vars.sort_by_key(|(k, _)| k.to_uppercase());
    let mut block: Vec<u16> = vars
        .iter()
        .flat_map(|(k, v)| format!("{k}={v}\0").encode_utf16().collect::<Vec<_>>())
        .collect();
    block.push(0);
    block
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn cmd<'a>(command_line: &'a str, env: &'a [(&'a str, &'a str)], timeout: Duration) -> HiddenCommand<'a> {
        HiddenCommand { command_line, env, current_dir: Box::leak(std::env::temp_dir().into_boxed_path()), timeout }
    }

    #[test]
    fn captures_stdout_env_and_exit_code() {
        let env = [("USAGE_METER_TEST", "hello")];
        let out = run(&cmd("cmd.exe /c echo %USAGE_METER_TEST%& exit 3", &env, Duration::from_secs(10))).unwrap();
        assert_eq!(out.exit_code, 3);
        assert_eq!(out.stdout.trim(), "hello");
    }

    #[test]
    fn runs_in_the_given_directory() {
        let out = run(&cmd("cmd.exe /c cd", &[], Duration::from_secs(10))).unwrap();
        let expected = std::env::temp_dir();
        let expected = expected.to_string_lossy();
        assert_eq!(out.stdout.trim().trim_end_matches('\\'), expected.trim_end_matches('\\'));
    }

    #[test]
    fn kills_on_timeout_including_children() {
        let started = Instant::now();
        // cmd starts ping as a child, which also holds the pipe; both must die.
        let result = run(&cmd("cmd.exe /c ping.exe -n 30 127.0.0.1", &[], Duration::from_millis(500)));
        assert_eq!(result, Err(RunError::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn missing_program_is_not_started() {
        let result = run(&cmd("usage-meter-no-such-program.exe", &[], Duration::from_secs(5)));
        assert_eq!(result, Err(RunError::NotStarted));
    }

    #[test]
    fn environment_block_overrides_case_insensitively_and_sorts() {
        let block = environment_block(&[("path", "X")]);
        let text = String::from_utf16_lossy(&block);
        let entries: Vec<&str> = text.split('\0').filter(|e| !e.is_empty()).collect();
        assert_eq!(entries.iter().filter(|e| e.to_uppercase().starts_with("PATH=")).count(), 1);
        assert!(entries.contains(&"path=X"));
        let keys: Vec<String> = entries.iter().map(|e| e.split('=').next().unwrap().to_uppercase()).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted);
        assert!(block.ends_with(&[0, 0]));
    }
}
