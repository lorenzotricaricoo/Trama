//! The memory limit the PDF reader's child sets on itself before it reads.
//!
//! The child limits itself rather than being limited by the parent: it is then limited
//! before it reads a byte of the file, with no moment in between, and the parent needs no
//! handle on it. Past the limit an allocation fails and the process ends, which the parent
//! reads as [`ReadError::Unreadable`](crate::document::ReadError::Unreadable).
//!
//! - **Windows:** a job object with a memory limit per process, which the child joins.
//!   Windows has no safe call for it: this is the only `unsafe` of the reader, three calls
//!   to the system, each with its reasons below. The same job also ends the process on an
//!   unhandled exception, so a crash never shows the system's error dialog.
//! - **Linux and macOS:** `setrlimit` on the address space, through `rustix`'s safe call.
//!   The address space counts more than the memory used (the libraries mapped, the stacks
//!   reserved), so it gets twice the limit. macOS may not enforce it; the deadline holds
//!   there whatever happens. Not built on macOS or Linux by its author: CI builds Linux.

/// Limits the memory of the calling process to about `bytes`; `false` when the system
/// refused, and the process goes on without a limit.
pub fn limit_own_memory(bytes: u64) -> bool {
    imp::limit(bytes)
}

#[cfg(windows)]
mod imp {
    use std::mem::size_of;

    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
        JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    #[allow(unsafe_code)]
    pub(super) fn limit(bytes: u64) -> bool {
        let Ok(bytes) = usize::try_from(bytes) else {
            return false;
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        info.ProcessMemoryLimit = bytes;
        let Ok(size) = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()) else {
            return false;
        };
        // SAFETY: both pointers may be null (default security, no name); the call reads
        // nothing else and returns a handle we own, or null when it fails.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return false;
        }
        // SAFETY: `job` is the handle created above, still open; `info` is a live,
        // initialised value of the type that `JobObjectExtendedLimitInformation` names, and
        // `size` is its size, so the call reads exactly that value and writes nothing.
        let set = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size,
            )
        };
        // SAFETY: `job` is open as above; `GetCurrentProcess` returns a pseudo-handle that
        // needs no closing and is always valid in its own process. The job's handle is
        // left open on purpose: the process ends soon, and the limit holds as long as it
        // runs. When it was not set, the handle is closed, once.
        unsafe {
            if set == 0 {
                CloseHandle(job);
                return false;
            }
            AssignProcessToJobObject(job, GetCurrentProcess()) != 0
        }
    }
}

#[cfg(unix)]
mod imp {
    use rustix::process::{Resource, Rlimit, setrlimit};

    pub(super) fn limit(bytes: u64) -> bool {
        let space = bytes.saturating_mul(2);
        setrlimit(
            Resource::As,
            Rlimit {
                current: Some(space),
                maximum: Some(space),
            },
        )
        .is_ok()
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    pub(super) fn limit(_bytes: u64) -> bool {
        false
    }
}
