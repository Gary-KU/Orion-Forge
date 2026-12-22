//! Windows ConPTY. Both ends use synchronous, non-inheritable pipes.
//! Reader, writer and reaper have independent ownership and blocking points.
use super::{ChildKiller, MasterPty, PtySize};
use std::{
    cell::Cell,
    fs::File,
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    path::Path,
    ptr::null_mut,
    sync::Arc,
};
use windows_sys::Win32::System::{
    Console::{COORD, HPCON},
    Pipes::CreatePipe,
};

#[cfg(test)]
mod compat_tests;
mod host;
mod process;

const PIPE_BYTES: u32 = 512 * 1024;

fn pipe() -> io::Result<(File, File)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: on success CreatePipe initializes two distinct owned handles.
    // A null SECURITY_ATTRIBUTES prevents handle inheritance by the child.
    unsafe {
        if CreatePipe(&mut read, &mut write, std::ptr::null(), PIPE_BYTES) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((File::from_raw_handle(read), File::from_raw_handle(write)))
    }
}

fn dimensions(size: PtySize) -> io::Result<COORD> {
    if !(1..=i16::MAX as u16).contains(&size.cols) || !(1..=i16::MAX as u16).contains(&size.rows) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid console size",
        ));
    }
    Ok(COORD {
        X: size.cols as i16,
        Y: size.rows as i16,
    })
}

fn check_hr(hr: i32) -> io::Result<()> {
    if hr < 0 {
        Err(io::Error::other(format!("ConPTY HRESULT 0x{hr:08X}")))
    } else {
        Ok(())
    }
}

pub(super) struct Master {
    api: &'static host::Api,
    console: HPCON,
    size: Cell<PtySize>,
    read: File,
    write: Cell<Option<File>>,
}

impl Master {
    pub(super) fn open(size: PtySize) -> io::Result<Self> {
        if let Some(api) = host::modern() {
            match Self::create(size, api) {
                Ok(pty) => return Ok(pty),
                // A policy may prevent launching OpenConsole even if its DLL
                // loaded. Discard this pipe pair before trying the OS host.
                Err(_) => return Self::create(size, &host::SYSTEM),
            }
        }
        Self::create(size, &host::SYSTEM)
    }

    fn create(size: PtySize, api: &'static host::Api) -> io::Result<Self> {
        let (input, write) = pipe()?;
        let (read, output) = pipe()?;
        let mut console = 0;
        let dims = dimensions(size)?;
        let flags = host::flags();
        // SAFETY: all arguments stay alive through this call. The pseudoconsole
        // duplicates the host ends. Never retain them here or EOF cannot arrive.
        check_hr(unsafe {
            (api.create)(
                dims,
                input.as_raw_handle(),
                output.as_raw_handle(),
                flags,
                &mut console,
            )
        })?;
        Ok(Self {
            api,
            console,
            size: Cell::new(size),
            read,
            write: Cell::new(Some(write)),
        })
    }

    pub(super) fn spawn(
        &self,
        program: &str,
        args: &[String],
        cwd: &Path,
        term: &str,
    ) -> io::Result<process::Child> {
        let child = process::spawn(self.console, program, args, cwd, term)?;
        if let Some(release) = self.api.release {
            // SAFETY: the first client is now attached. Release only the extra
            // host reference. The reaper must still close the HPCON exactly once.
            // A failed release leaves the original close-on-wait behavior intact.
            unsafe {
                release(self.console);
            }
        }
        Ok(child)
    }
}

impl MasterPty for Master {
    fn resize(&self, size: PtySize) -> anyhow::Result<()> {
        let dims = dimensions(size)?;
        // SAFETY: the terminal holds its master lock until resize returns.
        check_hr(unsafe { (self.api.resize)(self.console, dims) })?;
        self.size.set(size);
        Ok(())
    }

    fn get_size(&self) -> anyhow::Result<PtySize> {
        Ok(self.size.get())
    }

    fn try_clone_reader(&self) -> anyhow::Result<Box<dyn Read + Send>> {
        Ok(Box::new(self.read.try_clone()?))
    }

    fn take_writer(&self) -> anyhow::Result<Box<dyn Write + Send>> {
        self.write
            .take()
            .map(|w| Box::new(w) as _)
            .ok_or_else(|| anyhow::anyhow!("ConPTY writer already taken"))
    }
}

impl Drop for Master {
    fn drop(&mut self) {
        // SAFETY: matching close from the same API that allocated the HPCON.
        // Normally runs on pty-wait, while pty-read is still draining output.
        unsafe { (self.api.close)(self.console) }
    }
}
